//! Tests of COMCTL32's image: headers that parse, tables that end.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::memory::{system_handle32, system_images32_for, system_images64_for, NTDLL_SIZE};
use crate::pe::{data_directory, PeImage, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_I386};

/// COMCTL32's image in each kind of process: its machine, where it should
/// be, and all the system images there.
fn processes() -> Vec<(u16, u32, Vec<(u32, u32, Vec<u8>)>)> {
    vec![
        (IMAGE_FILE_MACHINE_I386, COMCTL32_HANDLE32, system_images32_for(false).into()),
        (IMAGE_FILE_MACHINE_I386, system_handle32(COMCTL32_HANDLE32, true), system_images32_for(true).into()),
        (IMAGE_FILE_MACHINE_AMD64, COMCTL32_HANDLE64, system_images64_for(IMAGE_FILE_MACHINE_AMD64).into()),
        (IMAGE_FILE_MACHINE_ARM64, COMCTL32_HANDLE64, system_images64_for(IMAGE_FILE_MACHINE_ARM64).into()),
    ]
}

#[test]
fn every_process_has_comctl32s_headers_at_its_handle_and_no_images_overlap() {
    for (machine, handle, images) in processes() {
        let (base, size, bytes) = images.iter().find(|image| image.0 == handle).expect("COMCTL32's image");
        let image = PeImage::parse(bytes.clone()).expect("the headers parse");
        assert_eq!((image.machine, image.is64), (machine, machine != IMAGE_FILE_MACHINE_I386));
        assert_eq!((image.image_base, image.size_of_image), (*base, *size));
        assert!(image.imports.is_empty(), "{machine:#x}");
        let mut spans: Vec<(u64, u64)> = images.iter().map(|&(base, size, _)| (base.into(), u64::from(base) + u64::from(size))).collect();
        spans.sort();
        assert!(spans.windows(2).all(|pair| pair[0].1 <= pair[1].0), "{spans:x?}");
        // (The last 64 KiB of 4 GiB are no process's.)
        assert!(spans.iter().all(|span| span.1 <= 0xFFFF_0000), "{spans:x?}");
    }
    assert_eq!(COMCTL32_SIZE64, NTDLL_SIZE);
}

#[test]
fn the_tables_of_imports_are_there_and_end_at_once() {
    // What the programs do: base + the directory's RVA, and on from
    // descriptor to descriptor while the DLL's name is not 0, which is at
    // 12 in an import descriptor and at 4 in a delay-load one.
    for (machine, handle, images) in processes() {
        let bytes = &images.iter().find(|image| image.0 == handle).unwrap().2;
        let headers_end = 0x98 + if machine == IMAGE_FILE_MACHINE_I386 { 0xE0 } else { 0xF0 };
        let size_of_headers = u32::from_le_bytes(bytes[0x98 + 60..0x98 + 64].try_into().unwrap());
        for (index, descriptor, name) in [(1, 20, 12), (13, 32, 4)] {
            let (rva, size) = data_directory(bytes, index).expect("a directory");
            assert_eq!(size, descriptor);
            assert!(rva >= headers_end && rva + size <= size_of_headers, "clear of the headers, and in them for a file's reader");
            let table = &bytes[rva as usize..(rva + size) as usize];
            assert!(table.iter().all(|&byte| byte == 0));
            assert_eq!(table[name..name + 4], [0; 4], "no DLL's name: the end");
        }
    }
}
