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

/// `rtlver2707.c`'s line for one call: its result, the last error and the
/// ranges it writes past the size.
fn written(x64: bool, name: &str, size: u32) -> String {
    use crate::win32::nt6::testing::Sparse;
    const AT: u32 = 0x1000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let dll = if name == "RtlGetVersion" { "ntdll.dll" } else { "KERNEL32.dll" };
    let mut result = 0;
    let after = [0xCCu8, 0x33].map(|fill| {
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        memory.write_bytes(AT, &[fill; 0x400]).unwrap();
        memory.write_u32(AT, size).unwrap();
        result = crate::win32::dispatch_with_memory(&ctx, &mut memory, dll, &crate::kernel::pe::ImportName::ByName(name.into()), &[AT], 0).unwrap().value;
        memory.read_bytes(AT, 0x400).unwrap()
    });
    let mut line = format!("{name} {size}: result={result:x} error={} written", ctx.shared.borrow().last_error);
    let mut start = None;
    for i in 4..=0x400 {
        let touched = i < 0x400 && (after[0][i], after[1][i]) != (0xCC, 0x33);
        match start {
            None if touched => start = Some(i),
            Some(first) if !touched => {
                line += &format!(" {first}-{i}");
                start = None;
            }
            _ => {}
        }
    }
    line
}

#[test]
fn the_version_calls_write_what_windows_writes_and_no_more() {
    for x64 in [false, true] {
        for line in include_str!("../testdata/rtlver2707-windows.txt").lines().filter(|l| !l.starts_with('#')) {
            let (name, size) = line.split_once(':').unwrap().0.split_once(' ').unwrap();
            assert_eq!(written(x64, name, size.parse().unwrap()), line, "x64 {x64}");
        }
    }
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
fn a_manifest_for_vista_and_later_needs_nt() {
    let with = |manifest: &str| {
        let mut file = crate::kernel::pe::testing::pe(false, false, &[], &[]);
        // Subsystem version 4.0, as NSIS writes it.
        file[0x58 + 48] = 4;
        let file = crate::kernel::resources::testing::with_manifests(file, &[(1, manifest.into())]);
        needs_nt(&crate::kernel::pe::PeImage::parse(file).unwrap())
    };
    assert!(with(r#"<assembly><trustInfo><security><requestedPrivileges><requestedExecutionLevel level="requireAdministrator" uiAccess="false"/></requestedPrivileges></security></trustInfo></assembly>"#));
    assert!(with(r#"<assembly><compatibility><application><supportedOS Id="{35138b9a-5d96-4fbd-8e2d-a2440225f93a}"/></application></compatibility></assembly>"#));
    // Common Controls 6 alone: Windows XP's, and no reason to say so.
    assert!(!with(r#"<assembly><dependency><dependentAssembly/></dependency></assembly>"#));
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
