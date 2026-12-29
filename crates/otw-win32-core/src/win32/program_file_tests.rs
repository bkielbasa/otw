//! Which programs' files are read in parts (#2853), and what is said of
//! one that cannot be read.

use super::*;
use crate::kernel::pe::testing::{big, pe, with_clr_header};
use crate::platform::sized::TestHeap;
use crate::win32::crt::TestDir;

const BIG: usize = CACHE_FROM as usize + 0x1_0000;

#[test]
fn a_big_native_program_is_read_in_parts_and_any_other_whole() {
    let folder = TestDir::new("program-file");
    let file = |name: &str, bytes: Vec<u8>| {
        let host = folder.join(name);
        std::fs::write(&host, bytes).unwrap();
        host
    };
    let native = |is64| pe(is64, false, &[("KERNEL32.dll", &["Sleep"])], &[]);
    for is64 in [false, true] {
        let host = file("BIG.EXE", big(native(is64), BIG));
        let (read, kept) = TestHeap::net(|| program(&host).unwrap());
        assert!(read.parts.is_some());
        assert!(kept < 0x1_0000, "{kept} bytes kept of {BIG}");
        assert_eq!((read.is64, read.imports.len()), (is64, 1));
        assert!(image(&host).unwrap().parts.is_some(), "CreateProcess' look at it too");
        let small = program(&file("SMALL.EXE", native(is64))).unwrap();
        assert!(small.parts.is_none());
    }
    // A .NET one for any CPU runs as a 64-bit one, made of all of it.
    let host = file("NET.EXE", big(with_clr_header(pe(false, false, &[], &[]), 1), BIG));
    let made = program(&host).unwrap();
    assert!(made.parts.is_none() && made.is64);
    assert!(!image(&host).unwrap().is64, "as the file says it");
}

#[test]
fn a_file_put_in_a_programs_place_is_another_program() {
    let folder = TestDir::new("program-file-replaced");
    let host = folder.join("APP.EXE");
    let mut bytes = big(pe(true, false, &[], &[]), BIG);
    let identity = |host: &Path| image(host).unwrap().parts.unwrap().identity().to_owned();
    std::fs::write(&host, &bytes).unwrap();
    let first = identity(&host);
    assert_eq!(identity(&host), first);
    let time = std::fs::metadata(&host).unwrap().modified().unwrap();
    // The same length and time (a drive's may be two seconds coarse),
    // another link: its time stamp in the header, after "PE\0\0", the
    // machine and the number of sections.
    let header = u32::from_le_bytes(bytes[0x3C..0x40].try_into().unwrap()) as usize;
    bytes[header + 8] ^= 1;
    std::fs::write(&host, &bytes).unwrap();
    std::fs::File::options().write(true).open(&host).unwrap().set_modified(time).unwrap();
    assert_ne!(identity(&host), first);
}

#[test]
fn what_is_wrong_with_a_file_is_told_apart() {
    let folder = TestDir::new("program-file-wrong");
    let host = folder.join("APP.EXE");
    assert!(matches!(program(&host), Err(Unread::File(_))), "not there");
    assert!(matches!(head(&host), Err(Unread::File(_))));
    std::fs::write(&host, vec![1u8; BIG]).unwrap();
    assert!(matches!(program(&host), Err(Unread::Image(_))), "no program");
    std::fs::write(&host, b"MZ").unwrap();
    assert_eq!(head(&host), Ok(b"MZ".to_vec()), "a short file's start is all of it");
    assert_eq!(Unread::from(std::io::Error::from(std::io::ErrorKind::OutOfMemory)), Unread::NoMemory);
}
