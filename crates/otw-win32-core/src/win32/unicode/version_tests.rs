//! Tests of which programs need Windows NT.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

fn hello() -> crate::kernel::pe::PeImage {
    let bytes = std::fs::read(concat!(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."), "/binaries/guests/HELLO.EXE")).unwrap();
    crate::kernel::pe::PeImage::parse(bytes).unwrap()
}

fn importing(dll: &str, name: &str) -> crate::kernel::pe::PeImage {
    let mut image = hello();
    image.imports.push(crate::kernel::pe::DllImport {
        dll: dll.into(),
        names: vec![crate::kernel::pe::ImportName::ByName(name.into())],
        original_thunk_rva: 0,
        first_thunk_rva: 0,
    });
    image
}

#[test]
fn unicode_programs_need_nt() {
    assert!(!needs_nt(&hello()));
    assert!(needs_nt(&importing("KERNEL32.dll", "CreateFileW")));
    assert!(needs_nt(&importing("USER32.dll", "RegisterClassW")));
    // Wide functions Windows 95 has do not count, nor other DLLs'.
    assert!(!needs_nt(&importing("USER32.dll", "MessageBoxW")));
    assert!(!needs_nt(&importing("MYLIB.dll", "CreateFileW")));
}

#[test]
fn a_dll_making_native_calls_needs_nt() {
    // msys-2.0.dll (#1894): NtCreateEvent and the like.
    assert!(imports_native_calls(&importing("ntdll.dll", "NtCreateEvent")));
    assert!(imports_native_calls(&importing("NTDLL.DLL", "NtQueryInformationToken")));
    assert!(!imports_native_calls(&importing("ntdll.dll", "RtlUnwind")));
    assert!(!imports_native_calls(&importing("ntdll.dll", "Ntohs")));
    assert!(!imports_native_calls(&importing("MYLIB.dll", "NtCreateEvent")));
    assert!(!imports_native_calls(&hello()));
}

#[test]
fn a_header_asking_for_windows_2000_needs_nt() {
    let mut image = hello();
    let pe = u32::from_le_bytes(image.bytes[0x3C..0x40].try_into().unwrap()) as usize;
    std::sync::Arc::make_mut(&mut image.bytes)[pe + 24 + 48..pe + 24 + 50].copy_from_slice(&5u16.to_le_bytes());
    assert!(needs_nt(&image));
}
