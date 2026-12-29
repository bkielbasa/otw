//! A thunk is a function a hook library can detour (#2530): its bytes, as
//! the library reads and patches them. (`cpu::detour_tests` runs them.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::testing::{detour, jump, length_arm64, length_x86, room};
use super::*;
use crate::iat::THUNK_BASE;

const WIDTHS: [Width; 3] = [Width::X86, Width::X64, Width::Arm64];

#[test]
fn a_thunk_begins_with_room_for_a_jump_to_anywhere() {
    for (width, jump_size) in [(Width::X86, 5), (Width::X64, 14), (Width::Arm64, 16)] {
        let at = u64::from(THUNK_BASE);
        assert_eq!(jump(width, at, 0x1234_5678).len(), jump_size);
        // All of the prologue and none of the system call after it: that
        // is where the kernel knows the import by.
        assert_eq!(room(width, &width.thunk(), jump_size), Some(width.call() as usize), "{width:?}");
    }
    // A 5-byte jump to a relay near by, as MinHook writes in a 64-bit
    // process.
    assert_eq!(room(Width::X64, &Width::X64.thunk(), 5), Some(5));
}

#[test]
fn what_the_kernels_thunks_were_has_no_room() {
    // int 0x80; ret; nop: two bytes, then the function's end.
    let old = [0xCD, 0x80, 0xC3, 0x90].repeat(8);
    assert_eq!(room(Width::X86, &old, 5), None);
    assert_eq!(room(Width::X64, &old, 5), None);
}

#[test]
fn a_detour_touches_no_neighbour() {
    for width in WIDTHS {
        let mut page = width.page();
        let stride = THUNK_STRIDE as usize;
        assert_eq!(page.len(), 0x1000);
        let at = u64::from(THUNK_BASE) + 5 * stride as u64;
        let detour = detour(width, &page[5 * stride..], at, 0x40_1000, 0x50_0000).unwrap();
        page[5 * stride..][..detour.patch.len()].copy_from_slice(&detour.patch);
        for (index, thunk) in page.chunks(stride).enumerate() {
            assert_eq!(thunk == width.thunk(), index != 5, "{width:?}, thunk {index}");
        }
        // Its own system call is as it was, too.
        assert_eq!(page[5 * stride..][width.call() as usize..stride], width.thunk()[width.call() as usize..]);
    }
}

#[test]
fn above_a_thunk_is_padding_a_library_may_write_its_jump_in() {
    // (MinHook: five bytes of int3, nop or 0 above a function too short,
    // for `jmp rel32`, reached by a two-byte jump.)
    for width in [Width::X86, Width::X64] {
        let thunk = width.thunk();
        assert!(thunk[THUNK_STRIDE as usize - 5..].iter().all(|&byte| byte == 0xCC), "{width:?}");
    }
}

#[test]
fn a_thunk_is_known_by_its_system_call() {
    for width in WIDTHS {
        let thunk = u64::from(THUNK_BASE) + 7 * u64::from(THUNK_STRIDE);
        let call = width.call_of(thunk);
        assert_eq!(width.thunk_of(call), thunk);
        let code = width.thunk();
        let at = width.call() as usize;
        let expected: &[u8] = if width == Width::Arm64 { &[0x01, 0, 0, 0xD4, 0xC0, 0x03, 0x5F, 0xD6] } else { &[0xCD, 0x80, 0xC3] };
        assert_eq!(&code[at..at + expected.len()], expected, "{width:?}");
    }
    assert_eq!([Width::of(false, false), Width::of(true, false), Width::of(true, true)], WIDTHS);
}

#[test]
fn twenty_thousand_imports_have_157_pages_and_no_thunk_crosses_one() {
    assert_eq!(region_size(20_000), 157 * 0x1000);
    assert_eq!(region_size(1), 0x1000);
    assert_eq!(region_size(0), 0);
    assert_eq!(0x1000 % THUNK_STRIDE, 0);
}

/// The test's own reader, on encodings from the manuals.
#[test]
fn the_reader_knows_whole_instructions_that_can_be_moved() {
    for (code, x86, x64) in [
        (&[0x8B, 0xFF][..], Some(2), Some(2)),                         // mov edi, edi
        (&[0x55], Some(1), Some(1)),                                   // push ebp
        (&[0x8B, 0x44, 0x24, 0x04], Some(4), Some(4)),                 // mov eax, [esp+4]
        (&[0xB8, 1, 2, 3, 4], Some(5), Some(5)),                       // mov eax, imm32
        (&[0x48, 0x83, 0xEC, 0x28], None, Some(4)),                    // sub rsp, 0x28 (dec eax; sub esp)
        (&[0x48, 0xB8, 1, 2, 3, 4, 5, 6, 7, 8], None, Some(10)),       // mov rax, imm64
        (&[0x0F, 0x1F, 0x44, 0, 0], Some(5), Some(5)),                 // nop dword [rax+rax+0]
        (&[0x66, 0x0F, 0x1F, 0x44, 0, 0], Some(6), Some(6)),           // nop word [rax+rax+0]
        (&[0x8B, 0x05, 0, 0, 0, 0], Some(6), None),                    // mov eax, [addr]; [rip+0]
        (&[0xCD, 0x80], Some(2), Some(2)),
        (&[0xC3, 0, 0, 0, 0, 0], None, None),
        (&[0xE9, 0, 0, 0, 0], None, None),
        (&[0xCC, 0xCC], None, None),
    ] {
        assert_eq!(length_x86(code, false), x86, "{code:02x?}");
        assert_eq!(length_x86(code, true), x64, "{code:02x?}");
    }
    for (word, taken) in [
        (0xD503_201Fu32, Some(4)), // nop
        (0xD400_0001, Some(4)),    // svc #0
        (0xA9BF_7BFD, Some(4)),    // stp x29, x30, [sp, #-16]!
        (0xD65F_03C0, None),       // ret
        (0x9400_0001, None),       // bl
        (0x5400_0040, None),       // b.eq
        (0xB400_0040, None),       // cbz
        (0x5800_0050, None),       // ldr x16, #8
        (0x9000_0000, None),       // adrp
        (0xD43E_0000, None),       // brk
    ] {
        assert_eq!(length_arm64(&word.to_le_bytes()), taken, "{word:#x}");
    }
}
