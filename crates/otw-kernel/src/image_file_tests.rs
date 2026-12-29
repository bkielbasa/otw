//! Images read from their files in parts (#2853) are those read whole.

use super::*;
use crate::loader::map_image;
use crate::pe::testing::{big, pe};
use crate::resources::{self, testing::with_manifests};

/// A program of about `size` bytes with imports, relocations and a
/// manifest, linked at `base` (0: 0x400000).
pub(crate) fn program(is64: bool, base: u64, size: usize) -> Vec<u8> {
    let file = pe(is64, false, &[("KERNEL32.dll", &["ExitProcess", "Sleep"])], &[]);
    let manifest = String::from("<assembly>of its own</assembly>");
    let mut file = with_manifests(big(file, size), &[(1, manifest)]);
    if base != 0 {
        file[0x58 + 24..0x58 + 32].copy_from_slice(&base.to_le_bytes());
    }
    file
}

fn in_parts(file: &[u8]) -> PeImage {
    parse(Arc::new(file.to_vec()), "a file").unwrap()
}

#[test]
fn an_image_read_in_parts_is_laid_out_as_one_read_whole() {
    // Linked where it is loaded, linked above 4 GiB (moved to 0x400000),
    // and moved as a DLL is.
    for (is64, base) in [(false, 0), (true, 0), (true, 0x1_4000_0000)] {
        // (More than the loader lays out at a time.)
        let file = program(is64, base, MAP_WINDOW + 0x3_0000);
        let whole = PeImage::parse(file.clone()).unwrap();
        let parts = in_parts(&file);
        assert_eq!(parts.image_base, whole.image_base);
        for at in [whole.image_base, 0x2345_0000] {
            let (mut whole, mut parts) = (whole.clone(), parts.clone());
            whole.image_base = at;
            parts.image_base = at;
            let expected = map_image("app.exe", &whole).unwrap();
            let laid_out = map_image("app.exe", &parts).unwrap();
            assert!(laid_out == expected, "64-bit {is64}, linked at {base:#x}, loaded at {at:#x}");
        }
    }
}

#[test]
fn an_image_read_in_parts_keeps_its_headers_and_resources_alone() {
    for is64 in [false, true] {
        let file = program(is64, 0, 0x20_0000);
        let whole = PeImage::parse(file.clone()).unwrap();
        let (parts, kept) = crate::sized::TestHeap::net(|| parse(Arc::new(file.clone()), "a file").unwrap());
        // (The test's file is a list, counted here.)
        let kept = kept - file.len() as i64;
        assert!(kept < 0x4000, "{kept} bytes of {}", file.len());
        assert_eq!(resources::manifest(&whole).as_deref(), Some("<assembly>of its own</assembly>"));
        assert_eq!(resources::manifest(&parts), resources::manifest(&whole));
        assert_eq!(resources::names(&parts, resources::RT_MANIFEST), [1]);
        assert_eq!(parts.dll_characteristics(), whole.dll_characteristics());
        assert_eq!(parts.stack_header(), whole.stack_header());
        assert_eq!(parts.is_il_only(), whole.is_il_only());
    }
}

#[test]
fn an_image_that_runs_above_4_gib_is_not_laid_out_from_parts() {
    // Without relocations: its low view and its high one are one memory.
    let mut file = program(true, 0x1_4000_0000, 0x2_0000);
    let relocations = 0x58 + 112 + 5 * 8;
    file[relocations..relocations + 8].fill(0);
    // (A file with no entry point is data, and has no such view.)
    file[0x58 + 16..0x58 + 20].copy_from_slice(&0x1000u32.to_le_bytes());
    let image = in_parts(&file);
    assert!(image.high_base().is_some());
    assert!(source("app.exe", &image).unwrap().is_none());
    assert!(map_image("app.exe", &image).is_err(), "never laid out from its headers alone");
}
