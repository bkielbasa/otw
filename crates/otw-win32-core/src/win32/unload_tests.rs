//! What counts as a return address; what programs see of an unloaded DLL
//! is in `unload2599_tests.rs`.

use super::*;
use crate::win32::nt6::testing::Sparse;

#[test]
fn a_return_address_follows_a_call() {
    let mut m = Sparse::new(8);
    let after = |m: &mut Sparse, code: &[u8]| {
        m.write_bytes(0x1000, &[0x90; 16]).unwrap();
        m.write_bytes(0x1010 - code.len() as u32, code).unwrap();
        follows_call(m, 0x1010)
    };
    // CALL rel32; CALL EAX, [RCX], [RAX+8], [RSP+RCX*4+8], [RIP+disp32],
    // [RSP+disp32].
    let calls: [&[u8]; 7] = [
        &[0xE8, 0x10, 0x20, 0, 0],
        &[0xFF, 0xD0],
        &[0xFF, 0x11],
        &[0xFF, 0x50, 0x08],
        &[0xFF, 0x54, 0x8C, 0x08],
        &[0xFF, 0x15, 0x10, 0x20, 0, 0],
        &[0xFF, 0x94, 0x24, 0x10, 0x20, 0, 0],
    ];
    for code in calls {
        assert!(after(&mut m, code), "{code:02X?}");
    }
    // PUSH [ECX], JMP EAX, INC EAX, MOV EAX, 0: no return address.
    let others: [&[u8]; 4] = [&[0xFF, 0x31], &[0xFF, 0xE0], &[0xFF, 0xC0], &[0xB8, 0, 0, 0, 0]];
    for code in others {
        assert!(!after(&mut m, code), "{code:02X?}");
    }
    assert!(!follows_call(&mut m, 3), "at the start of memory");
}
