//! GdipCreateHBITMAPFromBitmap's bitmap against what Windows Server 2025
//! and 2022 made of the same pixels (#2844; `hbm2844.c`, run 52581977735).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{x64, x86};

const PIXELS: [u32; 8] = [0x0000_0000, 0x00FF_8040, 0x0101_0101, 0x4040_2010, 0x8080_4020, 0x80FF_8040, 0xFFFF_8040, 0xFF00_0000];

/// (format, background, the pixels from the top row on). The sixth pixel
/// of the 32bppPARGB rows is no premultiplied colour; Windows' x64 and x86
/// make different things of it, so it is left out (0).
const WINDOWS: [(u32, u32, [u32; 8]); 9] = [
    (image::FORMAT_32BPP_ARGB, 0x0000_0000, [0x0000_0000, 0x0000_0000, 0x0100_0000, 0x4010_0804, 0x8040_2010, 0x8080_4020, 0xFFFF_8040, 0xFF00_0000]),
    (image::FORMAT_32BPP_PARGB, 0x0000_0000, [0x0000_0000, 0x0000_0000, 0x0101_0101, 0x4040_2010, 0x8080_4020, 0, 0xFFFF_8040, 0xFF00_0000]),
    (image::FORMAT_32BPP_RGB, 0x0000_0000, [0xFF00_0000, 0xFFFF_8040, 0xFF01_0101, 0xFF40_2010, 0xFF80_4020, 0xFFFF_8040, 0xFFFF_8040, 0xFF00_0000]),
    (image::FORMAT_32BPP_ARGB, 0x00FF_FFFF, [0x00FF_FFFF, 0x00FF_FFFF, 0x01FE_FEFE, 0x40CF_C7C3, 0x80BF_9F8F, 0x80FF_BF9F, 0xFFFF_8040, 0xFF00_0000]),
    (image::FORMAT_32BPP_PARGB, 0xFFFF_FFFF, [0x00FF_FFFF, 0x00FF_FFFF, 0x01FF_FFFF, 0x40FF_DFCF, 0x80FF_BF9F, 0, 0xFFFF_8040, 0xFF00_0000]),
    (image::FORMAT_32BPP_ARGB, 0x0020_4060, [0x0020_4060, 0x0020_4060, 0x0120_4060, 0x4028_384C, 0x8050_4040, 0x8090_6050, 0xFFFF_8040, 0xFF00_0000]),
    (image::FORMAT_32BPP_ARGB, 0x8020_4060, [0x0020_4060, 0x0020_4060, 0x0120_4060, 0x4028_384C, 0x8050_4040, 0x8090_6050, 0xFFFF_8040, 0xFF00_0000]),
    (image::FORMAT_32BPP_ARGB, 0xFF20_4060, [0x0020_4060, 0x0020_4060, 0x0120_4060, 0x4028_384C, 0x8050_4040, 0x8090_6050, 0xFFFF_8040, 0xFF00_0000]),
    (image::FORMAT_32BPP_PARGB, 0x0020_4060, [0x0020_4060, 0x0020_4060, 0x0121_4161, 0x4058_5058, 0x8090_6050, 0, 0xFFFF_8040, 0xFF00_0000]),
];

const SCAN: u32 = 0x10_0000;
const OUT: u32 = 0x10_1000;
const SECTION: u32 = 0x10_2000;

#[test]
fn the_hbitmap_is_a_premultiplied_section_with_the_pictures_alpha() {
    for (ctx, mut m) in [x64(), x86()] {
        let ptr = m.ptr_size();
        for (format, background, expected) in WINDOWS {
            let bytes: Vec<u8> = PIXELS.iter().flat_map(|p| p.to_le_bytes()).collect();
            m.write_bytes(SCAN, &bytes).unwrap();
            assert_eq!(dispatch(&ctx, &mut m, "GdipCreateBitmapFromScan0", &[4, 2, 16, format, SCAN, OUT]).unwrap().value, OK);
            let bitmap = m.read_u32(OUT).unwrap();
            assert_eq!(dispatch(&ctx, &mut m, "GdipCreateHBITMAPFromBitmap", &[bitmap, OUT, background]).unwrap().value, OK);
            let handle = m.read_u32(OUT).unwrap();
            // GetObject: 32 bits a pixel, its bits there, bottom-up.
            let size = if ptr == 8 { 104 } else { 84 };
            assert_eq!(gdi(&ctx, &mut m, "GDI32.dll", "GetObjectW", &[handle, size, SECTION]), size, "a DIB section");
            assert_eq!([4, 8, 12].map(|at| m.read_u32(SECTION + at).unwrap()), [4, 2, 16]);
            let header = if ptr == 8 { 32 } else { 24 };
            assert_eq!(m.read_u32(SECTION + header + 8), Some(2), "bottom-up");
            let bits = m.read_u32(SECTION + if ptr == 8 { 24 } else { 20 }).unwrap();
            let raw: Vec<u32> = (0..8).map(|i| m.read_u32(bits + 4 * i).unwrap()).collect();
            for (i, &want) in expected.iter().enumerate() {
                if i == 5 && want == 0 {
                    continue;
                }
                assert_eq!(raw[(i + 4) % 8], want, "pixel {i} of {format:x} over {background:08x}");
            }
            // What draws it (an image list) sees the alpha too.
            let seen = crate::win32::gdi::bitmap_argb(&ctx, &mut m, handle).unwrap();
            assert!(seen.alpha);
            assert_eq!(seen.pixels[3], expected[3]);
        }
    }
}
