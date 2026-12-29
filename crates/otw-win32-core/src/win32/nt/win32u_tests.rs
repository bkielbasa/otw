//! win32u's image in a process (#1602): its handle, its export table of
//! system call stubs laid out as NTDLL's, their system calls reaching
//! USER32's functions, and USER32's image with the return address of its
//! call of them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::win32u::*;
use super::*;
use crate::kernel::memory::{system_images32, system_images64, USER32_HANDLE32, USER32_HANDLE64, USER32_RETURN, WIN32U_HANDLE32, WIN32U_HANDLE64};
use crate::win32::gdi::dib_view_tests::Views;

/// A process (`x64` or 32-bit) with its system images' headers mapped and
/// NTDLL's and win32u's exports written, as it starts.
fn process(x64: bool) -> (ApiContext, Views) {
    let mut m = Views::new(if x64 { 8 } else { 4 });
    let images: Vec<(u32, u32, Vec<u8>)> = if x64 { system_images64().into() } else { system_images32().into() };
    for (base, _, headers) in images {
        m.write_bytes(base, &headers).unwrap();
    }
    let mut ctx = ApiContext::default();
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
    ctx.shared.borrow_mut().x64 = x64;
    ntdll_exports(&ctx, &mut m);
    (ctx, m)
}

#[test]
fn win32u_and_user32_are_images_at_their_handles() {
    for (x64, win32u, user32) in [(true, WIN32U_HANDLE64, USER32_HANDLE64), (false, WIN32U_HANDLE32, USER32_HANDLE32)] {
        let (ctx, mut m) = process(x64);
        assert_eq!(crate::win32::kernel32::process_module_handle(&ctx, "win32u.dll"), Some(win32u));
        assert_eq!(crate::win32::kernel32::process_module_handle(&ctx, "USER32.dll"), Some(user32));
        assert_eq!(crate::win32::kernel32::process_module_name(&ctx, win32u), Some("win32u.dll"));
        assert_eq!(crate::win32::kernel32::process_module_name(&ctx, user32), Some("USER32.dll"));
        assert!(crate::win32::dlls::builtin_dll("win32u.dll"));
        // USER32's return from its call of the stub: `ret`, inside its image.
        assert_eq!(m.read_bytes(user32 + USER32_RETURN, 1), Some(vec![0xC3]));
        assert_eq!(m.read_bytes(user32, 2), Some(b"MZ".to_vec()));
        let size = m.read_u32(user32 + 0x98 + 56).unwrap();
        assert!(USER32_RETURN < size, "SizeOfImage covers it");
    }
}

#[test]
fn win32us_exports_are_system_call_stubs_of_user32s_functions() {
    for x64 in [true, false] {
        let (ctx, mut m) = process(x64);
        let base = crate::win32::kernel32::process_module_handle(&ctx, "win32u.dll").unwrap();
        // The export directory (PE32+ at 0x98 + 112, PE32 at 0x98 + 96).
        let directory = m.read_u32(base + 0x98 + if x64 { 112 } else { 96 }).unwrap();
        assert_eq!(directory, 0x1000);
        let count = m.read_u32(base + directory + 24).unwrap();
        assert_eq!(count as usize, WIN32U_EXPORTS.len());
        let (functions, names) = (m.read_u32(base + directory + 28).unwrap(), m.read_u32(base + directory + 32).unwrap());
        for (index, &(name, user)) in WIN32U_EXPORTS.iter().enumerate() {
            let index = index as u32;
            let named = m.read_u32(base + names + 4 * index).unwrap();
            assert_eq!(crate::win32::read_cstr(&mut m, base + named), name.as_bytes());
            let stub = base + m.read_u32(base + functions + 4 * index).unwrap();
            let thunk = crate::win32::kernel32::import_thunk(&ctx, "user32.dll", user).unwrap();
            let (back, service) = win32u_stub_return(&ctx, name).unwrap();
            if x64 {
                // mov r10, rcx; mov eax, 0x1000 | n; syscall; ret
                let code = m.read_bytes(stub, 11).unwrap();
                assert_eq!(code[..4], [0x4C, 0x8B, 0xD1, 0xB8]);
                assert_eq!(code[4..8], (WIN32K_SERVICES | index).to_le_bytes());
                assert_eq!(code[8..], [0x0F, 0x05, 0xC3]);
                assert_eq!((back, service), (stub + 0x0A, WIN32K_SERVICES | index), "past the syscall");
                assert_eq!(service_thunk(&ctx, service), Some(thunk), "its system call is USER32's {user}");
            } else {
                // mov eax, n; mov edx, the image's service call; call edx; ret 4k
                let code = m.read_bytes(stub, 15).unwrap();
                assert_eq!(code[0], 0xB8);
                assert_eq!(code[1..5], index.to_le_bytes());
                assert_eq!(code[5], 0xBA);
                assert_eq!(code[6..10], (base + SERVICE_CALL32).to_le_bytes());
                assert_eq!(code[10..13], [0xFF, 0xD2, 0xC2]);
                let args = crate::win32::arg_count("user32.dll", &ImportName::ByName(user.into())).unwrap() as u16;
                assert_eq!(code[13..15], (args * 4).to_le_bytes());
                assert_eq!(back, stub + 0x0C, "past the call edx");
                assert_eq!(m.read_bytes(base + SERVICE_CALL32, 16), Some(service_call32(base)));
                let call = thunk + crate::kernel::thunk::Width::X86.call();
                assert_eq!(m.read_u32(base + SERVICE_TABLE32 + 4 * index), Some(call),"its system call is USER32's {user}");
            }
        }
        // NTDLL's services are not win32k's.
        assert_eq!(win32k_service(0), None);
        assert_eq!(win32k_service(WIN32K_SERVICES + WIN32U_EXPORTS.len() as u32), None);
    }
}

#[test]
fn win32us_x64_stubs_each_have_a_function_table_entry() {
    let (ctx, mut m) = process(true);
    let base = WIN32U_HANDLE64;
    let (rva, size) = (m.read_u32(base + 0x98 + 112 + 24).unwrap(), m.read_u32(base + 0x98 + 112 + 28).unwrap());
    assert_eq!(size as usize, 12 * WIN32U_EXPORTS.len());
    for (index, &(name, _)) in WIN32U_EXPORTS.iter().enumerate() {
        let (back, _) = win32u_stub_return(&ctx, name).unwrap();
        let entry = base + rva + 12 * index as u32;
        let (begin, end, unwind) = (m.read_u32(entry).unwrap(), m.read_u32(entry + 4).unwrap(), m.read_u32(entry + 8).unwrap());
        assert!(base + begin < back && back < base + end, "{name}: its entry covers the PC past its syscall");
        // UNWIND_INFO version 1, no prologue, no codes: the return
        // address at the stack pointer.
        assert_eq!(m.read_bytes(base + unwind, 4), Some(vec![1, 0, 0, 0]));
        assert_eq!(crate::win32::seh64::lookup(&ctx, &mut m, u64::from(back)), Some((u64::from(base), u64::from(entry))));
    }
}
