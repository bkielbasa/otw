//! OTW's own files of the DLLs it provides (#2349): the image is a PE
//! the loader's own parser reads, of the folder's kind, with an export
//! directory, the version resource and the mark that tells it apart.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::PeImage;

fn version_block() -> Vec<u8> {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    crate::win32::version::system_block(&ctx, "version.dll").expect("a DLL OTW provides")
}

#[test]
fn the_file_is_a_pe_of_its_folders_kind_with_exports_and_a_version() {
    let version = version_block();
    for x64 in [true, false] {
        let bytes = image("version.dll", x64, &version);
        assert!(is_own(&bytes));
        assert_eq!(bytes.len() % 0x200, 0, "whole file sections");
        let pe = PeImage::parse(bytes.clone()).expect("a PE");
        assert_eq!(pe.is64, x64);
        assert_eq!(pe.machine, if x64 { 0x8664 } else { 0x014C });
        assert_eq!(pe.preferred_base, if x64 { 0x1_8000_0000 } else { 0x1000_0000 });
        assert_eq!(pe.size_of_image, 0x3000);
        assert_eq!(pe.entry_rva, 0, "no code");
        assert!(pe.imports.is_empty());
        assert_eq!(pe.sections.len(), 2);
        // The export directory names the DLL and exports nothing.
        assert!(pe.export_directory.is_some());
        let name_at = 0x400 + 40;
        assert_eq!(&bytes[name_at..name_at + 12], b"version.dll\0");
        assert_eq!(u32::from_le_bytes(bytes[0x400 + 20..0x400 + 24].try_into().unwrap()), 0, "no functions");
        // The version resource is the block given: Windows 10's numbers
        // for a 64-bit program.
        assert_eq!(crate::win32::version::file_version_of(&bytes), Some([10, 0, 19045, 0]));
        assert_eq!(crate::kernel::resources::find(&pe, 16, Some(1)).as_deref(), Some(version.as_slice()));
        // It is laid out as any image is.
        let laid_out = crate::kernel::loader::map_image("version.dll", &pe).expect("laid out");
        assert_eq!(&laid_out[..2], b"MZ");
        assert_eq!(&laid_out[0x1000 + 40..0x1000 + 51], b"version.dll");
    }
}

#[test]
fn only_otws_own_file_has_the_mark() {
    let bytes = image("ntdll.dll", true, &version_block());
    assert_eq!(&bytes[0x40..0x50], MARK);
    assert!(!is_own(b"MZ"));
    assert!(!is_own(&[0u8; 0x100]));
    let mut other = bytes.clone();
    other[0x41] = b'x';
    assert!(!is_own(&other));
    // (A built-in program's file is not one.)
    assert!(!is_own(b"MZ OTW: the command prompt runs built in\r\n"));
}

#[test]
fn a_system_folders_dll_is_told_from_any_other_path() {
    assert_eq!(system_dll(b"C:\\WINDOWS\\System32\\Version.DLL"), Some((false, "Version.DLL".to_owned())));
    assert_eq!(system_dll(b"C:\\Windows\\SYSTEM\\gdi32.dll"), Some((false, "gdi32.dll".to_owned())));
    assert_eq!(system_dll(b"C:\\WINDOWS\\SysWOW64\\ntdll.dll"), Some((true, "ntdll.dll".to_owned())));
    assert_eq!(system_dll(b"C:\\WINDOWS\\System32\\drivers\\x.dll"), None);
    assert_eq!(system_dll(b"C:\\WINDOWS\\System32\\cmd.exe"), None);
    assert_eq!(system_dll(b"C:\\Program Files\\App\\version.dll"), None);
}
