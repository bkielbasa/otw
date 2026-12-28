//! GetSecurityDescriptorLength of absolute and self-relative descriptors
//! in a 32-bit and a 64-bit process, as RtlLengthSecurityDescriptor counts
//! them (#2544).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const SD: u64 = 0x1000;
const OWNER: u64 = 0x2000;
const GROUP: u64 = 0x2100;
const SACL: u64 = 0x2200;
const DACL: u64 = 0x2300;

fn call(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, x64: bool) -> u64 {
    let import = crate::win32::ImportName::ByName(name.into());
    let args = if x64 { Args::new(vec![SD], true) } else { Args::narrow(&[SD as u32]) };
    let outcome = SystemCalls::call(ctx, m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn a_descriptor_s_length_counts_the_header_of_its_form_and_width() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        let lengths = |ctx: &ApiContext, m: &mut Sparse| {
            [("ADVAPI32.dll", "GetSecurityDescriptorLength"), ("ntdll.dll", "RtlLengthSecurityDescriptor")].map(|(dll, name)| call(ctx, m, dll, name, x64))
        };
        // SIDs of one and two subauthorities (12 and 16 bytes), ACLs of
        // AclSize 8 and 28.
        m.write_bytes_at(OWNER, &[1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0]).unwrap();
        m.write_bytes_at(GROUP, &[1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 32, 2, 0, 0]).unwrap();
        m.write_bytes_at(SACL, &[2, 0, 8, 0, 0, 0, 0, 0]).unwrap();
        m.write_bytes_at(DACL, &[2, 0, 28, 0, 0, 0, 0, 0]).unwrap();
        // Absolute, with nothing: five pointers' room.
        m.write_bytes_at(SD, &[0; 48]).unwrap();
        m.write_bytes_at(SD, &[1, 0, 0, 0]).unwrap();
        let header = if x64 { 40 } else { 20 };
        assert_eq!(lengths(&ctx, &mut m), [header; 2], "x64 {x64}");
        // All four parts.
        m.write_bytes_at(SD, &[1, 0, 0x14, 0]).unwrap();
        let ptr = u64::from(m.1);
        for (index, part) in [OWNER, GROUP, SACL, DACL].into_iter().enumerate() {
            m.write_ptr_at(SD + ptr + ptr * index as u64, part).unwrap();
        }
        assert_eq!(lengths(&ctx, &mut m), [header + 12 + 16 + 8 + 28; 2], "x64 {x64}");
        // Self-relative: 20 bytes and the parts in both widths.
        m.write_bytes_at(SD, &[1, 0, 0x04, 0x80]).unwrap();
        for (index, offset) in [OWNER - SD, 0, 0, DACL - SD].into_iter().enumerate() {
            m.write_u32_at(SD + 4 + 4 * index as u64, offset as u32).unwrap();
        }
        assert_eq!(lengths(&ctx, &mut m), [20 + 12 + 28; 2], "x64 {x64}");
    }
}
