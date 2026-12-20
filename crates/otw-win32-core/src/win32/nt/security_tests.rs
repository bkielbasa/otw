//! Tests of access control lists.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::x64;

#[test]
fn aces_are_added_to_an_acl_while_it_has_room() {
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = x64();
    let sid = crate::win32::security::Sid::parse("S-1-16-4096").unwrap().to_bytes();
    let _ = memory.write_bytes(0x200, &sid);
    // An ACL of 28 bytes: room for one mandatory label (8 + 12) only.
    assert_eq!(super::call(&ctx, &mut memory, "InitializeAcl", &[0x100, 28, 2]).unwrap().wide, Some(1));
    assert_eq!(super::call(&ctx, &mut memory, "AddMandatoryAce", &[0x100, 2, 0, 1, 0x200]).unwrap().wide, Some(1));
    let acl = memory.read_bytes(0x100, 28).unwrap();
    assert_eq!(u16::from_le_bytes([acl[4], acl[5]]), 1);
    assert_eq!(&acl[8..12], &[0x11, 0, 20, 0], "SYSTEM_MANDATORY_LABEL_ACE");
    assert_eq!(crate::win32::security::acl::parse(&acl).unwrap().len(), 1);
    assert_eq!(super::call(&ctx, &mut memory, "AddAccessAllowedAce", &[0x100, 2, 0x1000_0000, 0x200]).unwrap().wide, Some(0));
    assert_eq!(ctx.shared.borrow().last_error, 1344);
}
