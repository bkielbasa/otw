//! Standard system icons (`IDI_APPLICATION`..`IDI_SHIELD`), their sizes,
//! origins and alpha/mask planes through `GetIconInfo` and `GetDIBits`
//! (#2934; measured on Windows Server 2025 and 2022 in
//! `scripts/windows-oracle/icon2934.c`, run 53287072058).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icon_loaded_tests::{call, process, BYTES, INFO};
use super::icon_planes::{draw_icon, icon_info, DI_IMAGE, DI_NORMAL};
use crate::win32::{dpi, nt6::testing::Sparse, ApiContext, GuestMemory};

const BMI: u32 = 0x4_0000;
const COL_BITS: u32 = 0x5_0000;
const MASK_BITS: u32 = 0x9_0000;
const MASK1_TD: u32 = 0xD_0000;
const MASK1_BU: u32 = 0xE_0000;
const BM_OUT: u32 = 0xF_0000;
const OUT_PTR: u32 = 0xF_1000;

/// Unpack `icon` with `icon_info`, inspect `GetObjectW` on both bitmaps,
/// and read `hbmColor` and `hbmMask` via `GetDIBits` (32-bit and 1-bit,
/// top-down and bottom-up).
fn inspect(ctx: &ApiContext, m: &mut Sparse, icon: u32) -> (i32, i32, u16, u16, Vec<u32>, Vec<u32>) {
    let ptr = m.ptr_size() as u32;
    assert!(icon_info(ctx, m, icon, u64::from(INFO), None), "icon {icon:#x} valid");
    assert_eq!(m.read_u32(INFO), Some(1), "fIcon");
    let at = if ptr == 8 { 16 } else { 12 };
    let mask = m.read_ptr(INFO + at).unwrap() as u32;
    let colour = m.read_ptr(INFO + at + ptr).unwrap() as u32;
    assert_ne!(mask, 0);
    assert_ne!(colour, 0);

    let bm_size = if ptr == 8 { 32u32 } else { 24 };
    assert_eq!(call(ctx, m, "GDI32.dll", "GetObjectW", &[mask, bm_size, BM_OUT]), bm_size);
    let (mw, mh) = (m.read_u32(BM_OUT + 4).unwrap() as i32, m.read_u32(BM_OUT + 8).unwrap() as i32);
    let mask_bpp = u16::from_le_bytes(m.read_bytes(BM_OUT + 18, 2).unwrap().try_into().unwrap());
    assert_eq!(call(ctx, m, "GDI32.dll", "GetObjectW", &[colour, bm_size, BM_OUT]), bm_size);
    let (cw, ch) = (m.read_u32(BM_OUT + 4).unwrap() as i32, m.read_u32(BM_OUT + 8).unwrap() as i32);
    let col_bpp = u16::from_le_bytes(m.read_bytes(BM_OUT + 18, 2).unwrap().try_into().unwrap());
    assert_eq!((mw, mh), (cw, ch));
    assert_eq!((m.read_u32(INFO + 4).unwrap() as i32, m.read_u32(INFO + 8).unwrap() as i32), (cw / 2, ch / 2), "centre hot spot");

    let write_bmi = |m: &mut Sparse, w: i32, h: i32, bpp: u16| {
        m.write_bytes(BMI, &[0xCC; 64]);
        let mut head: Vec<u8> = [40u32, w as u32, h as u32].into_iter().flat_map(u32::to_le_bytes).collect();
        head.extend(1u16.to_le_bytes());
        head.extend(bpp.to_le_bytes());
        head.extend([0u8; 24]);
        m.write_bytes(BMI, &head);
    };
    let dc = call(ctx, m, "USER32.dll", "GetDC", &[0]);
    write_bmi(m, cw, -ch, 32);
    assert_eq!(call(ctx, m, "GDI32.dll", "GetDIBits", &[dc, colour, 0, ch as u32, COL_BITS, BMI, 0]), ch as u32);
    assert_eq!(call(ctx, m, "GDI32.dll", "GetDIBits", &[dc, mask, 0, ch as u32, MASK_BITS, BMI, 0]), ch as u32);

    // 1-bit top-down and bottom-up GetDIBits on hbmMask.
    write_bmi(m, cw, -ch, 1);
    assert_eq!(call(ctx, m, "GDI32.dll", "GetDIBits", &[dc, mask, 0, ch as u32, MASK1_TD, BMI, 0]), ch as u32);
    assert_eq!(m.read_u32(BMI + 40).unwrap() & 0xFF_FFFF, 0x00_0000);
    assert_eq!(m.read_u32(BMI + 44).unwrap() & 0xFF_FFFF, 0xFF_FFFF);
    write_bmi(m, cw, ch, 1);
    assert_eq!(call(ctx, m, "GDI32.dll", "GetDIBits", &[dc, mask, 0, ch as u32, MASK1_BU, BMI, 0]), ch as u32);

    let count = (cw * ch) as usize;
    let col32: Vec<u32> = (0..count).map(|i| m.read_u32(COL_BITS + 4 * i as u32).unwrap()).collect();
    let mask32: Vec<u32> = (0..count).map(|i| m.read_u32(MASK_BITS + 4 * i as u32).unwrap() & 0xFF_FFFF).collect();
    let stride1 = ((cw as usize + 31) / 32) * 4;
    let td1 = m.read_bytes(MASK1_TD, stride1 * ch as usize).unwrap();
    let bu1 = m.read_bytes(MASK1_BU, stride1 * ch as usize).unwrap();
    for y in 0..ch as usize {
        for x in 0..cw as usize {
            let want = usize::from(mask32[y * cw as usize + x] != 0);
            let b_td = usize::from((td1[y * stride1 + x / 8] >> (7 - x % 8)) & 1);
            let b_bu = usize::from((bu1[(ch as usize - 1 - y) * stride1 + x / 8] >> (7 - x % 8)) & 1);
            assert_eq!(b_td, want, "1-bpp top-down mask at ({x},{y})");
            assert_eq!(b_bu, want, "1-bpp bottom-up mask at ({x},{y})");
        }
    }

    call(ctx, m, "GDI32.dll", "DeleteObject", &[mask]);
    call(ctx, m, "GDI32.dll", "DeleteObject", &[colour]);
    call(ctx, m, "USER32.dll", "ReleaseDC", &[0, dc]);
    (cw, ch, mask_bpp, col_bpp, col32, mask32)
}

fn assert_smooth_alpha_planes(label: &str, (w, h, mask_bpp, col_bpp, col32, mask32): &(i32, i32, u16, u16, Vec<u32>, Vec<u32>)) {
    let (w, h) = (*w as usize, *h as usize);
    assert_eq!((*mask_bpp, *col_bpp), (1, 32), "{label}: 1-bpp mask and 32-bpp colour");
    for (cx, cy) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
        let i = cy * w + cx;
        assert_eq!(col32[i] >> 24, 0, "{label}: corner ({cx},{cy}) alpha 0");
        assert_eq!(mask32[i], 0xFF_FFFF, "{label}: corner ({cx},{cy}) mask 1");
    }
    let has_opaque = col32.iter().any(|&p| p >> 24 == 255);
    let has_partial = col32.iter().any(|&p| (1..=254).contains(&(p >> 24)));
    let straight = col32.iter().any(|&p| {
        let a = p >> 24;
        (1..=254).contains(&a) && ((p >> 16 & 0xFF) > a || (p >> 8 & 0xFF) > a || (p & 0xFF) > a)
    });
    assert!(has_opaque, "{label}: opaque interior pixels");
    assert!(has_partial, "{label}: anti-aliased partial-alpha edge pixels");
    assert!(straight, "{label}: straight RGB colours at partial alpha");
    for (i, (&p, &m)) in col32.iter().zip(mask32.iter()).enumerate() {
        if m != 0 {
            assert_eq!(p >> 24, 0, "{label}: pixel {i} with mask 1 must have alpha 0");
        } else {
            assert!(p >> 24 > 0, "{label}: pixel {i} with mask 0 must have alpha > 0");
        }
    }
}

#[test]
fn standard_icons_have_32_bit_alpha_planes_and_clear_corners_as_windows() {
    for ptr in [4u32, 8] {
        let (ctx, mut m) = process(ptr);
        for id in 32512..=32518u32 {
            let h1 = call(&ctx, &mut m, "USER32.dll", "LoadIconW", &[0, id]);
            let h2 = call(&ctx, &mut m, "USER32.dll", "LoadIconW", &[0, id]);
            assert_ne!(h1, 0, "IDI {id}");
            assert_eq!(h1, h2, "IDI {id} is a shared handle");
            let checked = inspect(&ctx, &mut m, h1);
            assert_eq!((checked.0, checked.1), (32, 32), "IDI {id} at 96 DPI");
            assert_smooth_alpha_planes(&format!("IDI_{id}_{ptr}"), &checked);

            // DestroyIcon returns 1 and leaves the shared system icon alive.
            assert_eq!(call(&ctx, &mut m, "USER32.dll", "DestroyIcon", &[h1]), 1);
            assert!(icon_info(&ctx, &mut m, h1, u64::from(INFO), None), "shared IDI {id} survives DestroyIcon");

            // GetIconInfoExW reports wResID = id, szModName = "USER32".
            let ex_size = (16 + 2 * ptr + 2 + 1040).next_multiple_of(ptr);
            m.write_bytes(INFO, &vec![0u8; ex_size as usize]);
            m.write_u32(INFO, ex_size);
            assert!(icon_info(&ctx, &mut m, h1, u64::from(INFO), Some(true)));
            let names = INFO + 16 + 2 * ptr;
            let res_id = u16::from_le_bytes(m.read_bytes(names, 2).unwrap().try_into().unwrap()) as u32;
            let mod_units: Vec<u16> = m.read_bytes(names + 2, 20).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            assert_eq!((res_id, String::from_utf16_lossy(&mod_units).as_str()), (id, "USER32"));
        }

        // "#32514" with NULL instance finds the same shared IDI_QUESTION.
        let hash_q: Vec<u8> = "#32514\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        m.write_bytes(BYTES, &hash_q);
        let by_hash = call(&ctx, &mut m, "USER32.dll", "LoadIconW", &[0, BYTES]);
        let by_id = call(&ctx, &mut m, "USER32.dll", "LoadIconW", &[0, 32514]);
        assert_eq!(by_hash, by_id);
    }
}

#[test]
fn standard_icons_scale_smoothly_to_dpi_and_asked_sizes() {
    // 1. At 125% DPI (120 DPI) for a DPI-aware process: LoadIcon,
    // LoadIconMetric and SHGetStockIconInfo give 40x40 (large) and 20x20 (small).
    dpi::set_system_dpi(120);
    let (ctx, mut m) = process(8);
    ctx.shared.borrow_mut().gui.ext.get_mut::<dpi::ProcessDpi>().set_aware();
    let q40 = call(&ctx, &mut m, "USER32.dll", "LoadIconW", &[0, 32514]);
    let checked = inspect(&ctx, &mut m, q40);
    assert_eq!((checked.0, checked.1), (40, 40), "LoadIcon at 125% DPI is 40x40");
    assert_smooth_alpha_planes("LoadIcon_125pct", &checked);

    assert_eq!(call(&ctx, &mut m, "COMCTL32.dll", "LoadIconMetric", &[0, 32514, 0, OUT_PTR]), 0);
    let lim_sm = m.read_ptr(OUT_PTR).unwrap() as u32;
    let checked_sm = inspect(&ctx, &mut m, lim_sm);
    assert_eq!((checked_sm.0, checked_sm.1), (20, 20), "LoadIconMetric LIM_SMALL at 125% DPI is 20x20");
    assert_smooth_alpha_planes("LoadIconMetric_sm_125pct", &checked_sm);

    assert_eq!(call(&ctx, &mut m, "COMCTL32.dll", "LoadIconMetric", &[0, 32514, 1, OUT_PTR]), 0);
    let lim_lg = m.read_ptr(OUT_PTR).unwrap() as u32;
    assert_eq!(inspect(&ctx, &mut m, lim_lg).0, 40, "LoadIconMetric LIM_LARGE at 125% DPI is 40x40");

    // SHGetStockIconInfo at 125% DPI: SHGSI_ICON -> 40x40, | SHGSI_SMALLICON -> 20x20.
    let sii = 0xF_2000u32;
    for (flags, want) in [(0x100u32, 40), (0x101, 20), (0x104, 40)] {
        m.write_bytes(sii, &[0; 0x220]);
        m.write_u32(sii, 0x218);
        assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "SHGetStockIconInfo", &[23, flags, sii]), 0);
        let h = m.read_ptr(sii + 8).unwrap() as u32;
        let got = inspect(&ctx, &mut m, h);
        assert_eq!((got.0, got.1), (want, want), "SHGetStockIconInfo flags {flags:#x}");
        assert_smooth_alpha_planes("SHGetStockIconInfo", &got);
        assert_eq!(call(&ctx, &mut m, "USER32.dll", "DestroyIcon", &[h]), 1);
        assert!(!icon_info(&ctx, &mut m, h, u64::from(INFO), None), "stock icon handle is non-shared");
    }
    dpi::set_system_dpi(dpi::BASE_DPI);

    // 2. LoadImageW(0, 32514, IMAGE_ICON, cx, cy, LR_SHARED), LoadIconWithScaleDown,
    // SHDefExtractIconW, CopyIcon and CopyImage at 96 DPI.
    let (ctx, mut m) = process(8);
    for (cx, cy, want) in [(0u32, 0u32, 32), (16, 16, 16), (20, 20, 20), (32, 32, 32), (40, 40, 40), (48, 48, 48), (64, 64, 64)] {
        let h1 = call(&ctx, &mut m, "USER32.dll", "LoadImageW", &[0, 32514, 1, cx, cy, 0x8000]);
        let h2 = call(&ctx, &mut m, "USER32.dll", "LoadImageW", &[0, 32514, 1, cx, cy, 0x8000]);
        assert_eq!(h1, h2, "LR_SHARED at {cx}x{cy}");
        let got = inspect(&ctx, &mut m, h1);
        assert_eq!((got.0, got.1), (want, want), "LoadImageW {cx}x{cy}");
        assert_smooth_alpha_planes(&format!("LoadImage_{want}"), &got);
        assert_eq!(call(&ctx, &mut m, "USER32.dll", "DestroyIcon", &[h1]), 1);
        assert!(icon_info(&ctx, &mut m, h1, u64::from(INFO), None), "LR_SHARED survives DestroyIcon");
    }

    for (cx, cy, want) in [(0u32, 0u32, (256, 256)), (16, 16, (16, 16)), (20, 20, (20, 20)), (40, 40, (40, 40)), (64, 64, (64, 64)), (40, 24, (40, 24))] {
        assert_eq!(call(&ctx, &mut m, "COMCTL32.dll", "LoadIconWithScaleDown", &[0, 32514, cx, cy, OUT_PTR]), 0);
        let h = m.read_ptr(OUT_PTR).unwrap() as u32;
        let got = inspect(&ctx, &mut m, h);
        assert_eq!((got.0, got.1), want, "LoadIconWithScaleDown {cx}x{cy}");
        assert_smooth_alpha_planes(&format!("ScaleDown_{cx}x{cy}"), &got);
    }
    m.write_ptr(OUT_PTR, 0x1234);
    assert_eq!(call(&ctx, &mut m, "COMCTL32.dll", "LoadIconWithScaleDown", &[0, 32519, 32, 32, OUT_PTR]), 0x8007_0715);
    assert_eq!(m.read_ptr(OUT_PTR), Some(0));

    // SHDefExtractIconW("imageres.dll", -32514, 0, &lg, &sm, MAKELONG(40, 20)):
    // Qt's exact stock-icon extraction at 125% DPI.
    let path: Vec<u8> = "imageres.dll\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes(BYTES, &path);
    assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "SHDefExtractIconW", &[BYTES, (-32514i32) as u32, 0, OUT_PTR, OUT_PTR + 8, 40 | (20 << 16)]), 0);
    let (lg, sm) = (m.read_ptr(OUT_PTR).unwrap() as u32, m.read_ptr(OUT_PTR + 8).unwrap() as u32);
    let (got_lg, got_sm) = (inspect(&ctx, &mut m, lg), inspect(&ctx, &mut m, sm));
    assert_eq!((got_lg.0, got_lg.1), (40, 40));
    assert_eq!((got_sm.0, got_sm.1), (20, 20));
    assert_smooth_alpha_planes("SHDefExtract_40", &got_lg);
    assert_smooth_alpha_planes("SHDefExtract_20", &got_sm);

    // CopyIcon and CopyImage(base, IMAGE_ICON, 40, 40, 0).
    let base = call(&ctx, &mut m, "USER32.dll", "LoadIconW", &[0, 32514]);
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "CopyImage", &[base, 1, 0, 0, 4]), base, "LR_COPYRETURNORG");
    let copy40 = call(&ctx, &mut m, "USER32.dll", "CopyImage", &[base, 1, 40, 40, 0]);
    assert_ne!(copy40, base);
    let got_copy = inspect(&ctx, &mut m, copy40);
    assert_eq!((got_copy.0, got_copy.1), (40, 40));
    assert_smooth_alpha_planes("CopyImage_40", &got_copy);
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "DestroyIcon", &[copy40]), 1);
    assert!(!icon_info(&ctx, &mut m, copy40, u64::from(INFO), None), "copy destroyed");
}

#[test]
fn non_alpha_icons_keep_zero_alpha_in_get_dibits_and_draw_alpha_on_dib_sections() {
    let (ctx, mut m) = process(8);
    // 1. 4-bpp icon from CreateIconFromResourceEx: 32-bpp colour bitmap, all alpha 0.
    let dib4 = super::icon_loaded_tests::image_of("pal4");
    m.write_bytes(BYTES, &dib4);
    let pal4 = call(&ctx, &mut m, "USER32.dll", "CreateIconFromResourceEx", &[BYTES, dib4.len() as u32, 1, 0x0003_0000, 0, 0, 0]);
    let (_, _, mask_bpp, col_bpp, col32, mask32) = inspect(&ctx, &mut m, pal4);
    assert_eq!((mask_bpp, col_bpp), (1, 32));
    assert!(col32.iter().all(|&p| p >> 24 == 0), "4-bpp icon's hbmColor must have alpha 0x00, never 0xFF");
    assert_eq!((mask32[2 * 16 + 2], mask32[2 * 16 + 10]), (0, 0xFF_FFFF));

    // 2. 24-bpp icon from CreateIconIndirect: 32-bpp colour bitmap, all alpha 0.
    let dc = call(&ctx, &mut m, "GDI32.dll", "CreateCompatibleDC", &[0]);
    let mut head24: Vec<u8> = [40u32, 16, (-16i32) as u32].into_iter().flat_map(u32::to_le_bytes).collect();
    head24.extend(1u16.to_le_bytes());
    head24.extend(24u16.to_le_bytes());
    head24.extend([0u8; 24]);
    m.write_bytes(BMI, &head24);
    let sec24 = call(&ctx, &mut m, "GDI32.dll", "CreateDIBSection", &[dc, BMI, 0, OUT_PTR, 0, 0]);
    let bits24 = m.read_ptr(OUT_PTR).unwrap() as u32;
    m.write_bytes(bits24, &[0x56, 0x34, 0x12]);
    m.write_bytes(BYTES, &[0x00u8, 0xFF].repeat(16));
    let mask1 = call(&ctx, &mut m, "GDI32.dll", "CreateBitmap", &[16, 16, 1, 1, BYTES]);
    m.write_u32(INFO, 1);
    m.write_u32(INFO + 4, 0);
    m.write_u32(INFO + 8, 0);
    m.write_ptr(INFO + 16, u64::from(mask1));
    m.write_ptr(INFO + 24, u64::from(sec24));
    let ddb24 = call(&ctx, &mut m, "USER32.dll", "CreateIconIndirect", &[INFO]);
    let (_, _, mask_bpp, col_bpp, col32, mask32) = inspect(&ctx, &mut m, ddb24);
    assert_eq!((mask_bpp, col_bpp), (1, 32));
    assert!(col32.iter().all(|&p| p >> 24 == 0), "24-bpp icon's hbmColor must have alpha 0x00");
    assert_eq!((mask32[0], mask32[10]), (0, 0xFF_FFFF));

    // 3. DrawIconEx onto a 32-bit DIB section writes premultiplied alpha for
    // an alpha icon (IDI_QUESTION), matching Windows (icon2106.c, icon2934.c).
    let q = call(&ctx, &mut m, "USER32.dll", "LoadIconW", &[0, 32514]);
    let mut head32: Vec<u8> = [40u32, 32, (-32i32) as u32].into_iter().flat_map(u32::to_le_bytes).collect();
    head32.extend(1u16.to_le_bytes());
    head32.extend(32u16.to_le_bytes());
    head32.extend([0u8; 24]);
    m.write_bytes(BMI, &head32);
    let sec32 = call(&ctx, &mut m, "GDI32.dll", "CreateDIBSection", &[dc, BMI, 0, OUT_PTR, 0, 0]);
    let bits32 = m.read_ptr(OUT_PTR).unwrap() as u32;
    call(&ctx, &mut m, "GDI32.dll", "SelectObject", &[dc, sec32]);
    assert!(draw_icon(&ctx, &mut m, dc, 0, 0, q, (32, 32), DI_NORMAL));
    assert_eq!(m.read_u32(bits32).unwrap() >> 24, 0, "corner stays transparent on 32-bit DIB section");
    assert_eq!(m.read_u32(bits32 + 4 * (16 * 32 + 16)).unwrap() >> 24, 0xFF, "centre gets opaque alpha on 32-bit DIB section");
    assert!(draw_icon(&ctx, &mut m, dc, 0, 0, q, (32, 32), DI_IMAGE));
    let (_, _, _, _, q_col, _) = inspect(&ctx, &mut m, q);
    let di_img: Vec<u32> = (0..1024).map(|i| m.read_u32(bits32 + 4 * i).unwrap()).collect();
    assert_eq!(di_img, q_col, "DI_IMAGE writes straight 32-bit ARGB onto a 32-bit DIB section");
}
