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

#[test]
fn the_current_users_key_path_is_registry_user_and_the_users_sid() {
    // Chromium's chrome_elf.dll (OBS Studio's browser plugin, #1916)
    // reads RtlFormatCurrentUserKeyPath's string; the stub left it as it
    // was and the plugin read a NULL buffer. Windows (`qt1916-windows.txt`
    // `fcukp`): S_OK, the user's SID, NUL-terminated, from the process
    // heap; RtlFreeUnicodeString empties it.
    use crate::win32::GuestMemory;
    let windows = include_str!("../testdata/qt1916-windows.txt");
    assert!(windows.contains("fcukp status=00000000 same-as-user=1 length-is-text=1"));
    assert!(windows.contains("nul=1 heap=1") && windows.contains("fcukp freed length=0 max=0 buffer=0"));
    for (ctx, mut memory) in [crate::win32::nt6::testing::x64(), crate::win32::nt6::testing::x86()] {
        let wide = memory.ptr_size() == 8;
        let sid = crate::win32::security::handles::effective(&ctx).user.sid.to_string();
        let _ = memory.write_bytes(0x300, &[0xAB; 16]);
        assert_eq!(super::call(&ctx, &mut memory, "RtlFormatCurrentUserKeyPath", &[0x300]).unwrap().value, 0);
        let header = memory.read_bytes(0x300, 16).unwrap();
        let (length, maximum) = (u16::from_le_bytes([header[0], header[1]]) as usize, u16::from_le_bytes([header[2], header[3]]) as usize);
        let buffer = if wide { u64::from_le_bytes(header[8..16].try_into().unwrap()) as u32 } else { u32::from_le_bytes(header[4..8].try_into().unwrap()) };
        let text = format!("\\REGISTRY\\USER\\{sid}");
        assert_eq!(length, text.len() * 2, "wide={wide}");
        assert!(maximum > length);
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        assert_eq!(memory.read_bytes(buffer, units.len()).unwrap(), units, "wide={wide}: {text}, NUL-terminated");
        super::call(&ctx, &mut memory, "RtlFreeUnicodeString", &[0x300]).unwrap();
        let header = memory.read_bytes(0x300, if wide { 16 } else { 8 }).unwrap();
        assert!(header[..4].iter().all(|&b| b == 0) && header[if wide { 8 } else { 4 }..].iter().all(|&b| b == 0), "emptied");
    }
}
