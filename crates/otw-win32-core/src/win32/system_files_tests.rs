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
    for (machine, x64) in [(0x8664, true), (0x014C, false), (0xAA64, true)] {
        let bytes = image("version.dll", machine, &version, &system_exports::of_machine("version.dll", machine), &[]);
        assert!(is_own(&bytes));
        assert_eq!(bytes.len() % 0x200, 0, "whole file sections");
        let pe = PeImage::parse(bytes.clone()).expect("a PE");
        assert_eq!(pe.is64, x64);
        assert_eq!(pe.machine, machine);
        assert_eq!(pe.preferred_base, if x64 { 0x1_8000_0000 } else { 0x1000_0000 });
        assert_eq!(pe.size_of_image, 0x4000);
        assert_eq!(pe.entry_rva, 0, "no entry point");
        assert!(pe.imports.is_empty());
        assert_eq!(pe.sections.iter().map(|s| s.name_string()).collect::<Vec<_>>(), [".text", ".rdata", ".rsrc"]);
        // The header's marks are those of Windows' own file but for
        // control flow guard (0x4000), which OTW's code has not.
        let said = crate::win32::system_exports::tests::windows(if x64 { "version.dll file" } else { "x86 version.dll file" });
        let head = u32::from_le_bytes(bytes[0x3C..0x40].try_into().unwrap()) as usize;
        let word = |at: usize| u16::from_le_bytes(bytes[head + at..head + at + 2].try_into().unwrap());
        let mine = format!("magic 0x{:03X}; characteristics 0x{:04X}; dll characteristics 0x{:04X}", word(24), word(22), word(24 + 70) | 0x4000);
        assert!(said.contains(&mine), "{mine}: {said}");
        if machine != 0xAA64 {
            assert!(said.starts_with(&format!("machine 0x{machine:04X}")), "{said}");
        }
        // The export directory names the DLL and has its functions.
        let exports = pe.export_directory.as_ref().expect("exports");
        assert!(exports.rva_for_name("GetFileVersionInfoW").is_some_and(|rva| (0x1000..0x2000).contains(&rva)), "code in .text");
        assert!(exports.names.len() >= 10, "{} names", exports.names.len());
        // The version resource is the block given: Windows 10's numbers
        // for a 64-bit program.
        assert_eq!(crate::win32::version::file_version_of(&bytes), Some([10, 0, 19045, 0]));
        assert_eq!(crate::kernel::resources::find(&pe, 16, Some(1)).as_deref(), Some(version.as_slice()));
        // It is laid out as any image is.
        let laid_out = crate::kernel::loader::map_image("version.dll", &pe).expect("laid out");
        assert_eq!(&laid_out[..2], b"MZ");
        assert_eq!(laid_out.len(), 0x4000);
    }
}

#[test]
fn only_otws_own_file_has_the_mark() {
    let bytes = image("ntdll.dll", 0x8664, &version_block(), &[], &[]);
    assert_eq!(&bytes[0x40..0x50], MARK);
    assert_eq!(&bytes[0x50..0x54], &LAYOUT.to_le_bytes());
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
