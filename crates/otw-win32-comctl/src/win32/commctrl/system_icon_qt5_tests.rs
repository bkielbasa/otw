//! Qt 5's `HICON`-to-`QPixmap` pipelines (`GetIconInfo` + `GetDIBits` and
//! `CreateDIBSection` + `DrawIconEx` + `GetDIBits`) on `LoadIcon(0,
//! IDI_QUESTION)` at 100 % and 125 % DPI, on masked non-alpha icons, and
//! on image-only shell icons (#2934; measured in `icon2934.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::{dpi, nt6::testing::Sparse};

const INFO: u32 = 0x2_0000;
const BM: u32 = 0x2_1000;
const BMI: u32 = 0x2_2000;
const OUT_PTR: u32 = 0x2_3000;
const BYTES: u32 = 0x2_4000;
const IMG_BITS: u32 = 0x4_0000;
const MSK_BITS: u32 = 0x6_0000;

fn call(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    if m.1 == 8 {
        let wide = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        crate::win32::x64::call(ctx, m, dll, &ImportName::ByName(name.into()), &wide, 0)
            .unwrap_or_else(|| panic!("{name} not handled"))
            .value
    } else {
        crate::win32::dispatch_with_memory(ctx, m, dll, &ImportName::ByName(name.into()), args, 0)
            .unwrap_or_else(|| panic!("{name} not handled"))
            .value
    }
}

fn write_bmi32(m: &mut Sparse, w: i32, h: i32) {
    m.write_bytes(BMI, &[0; 44]);
    let mut head: Vec<u8> = [40u32, w as u32, (-h) as u32].into_iter().flat_map(u32::to_le_bytes).collect();
    head.extend(1u16.to_le_bytes());
    head.extend(32u16.to_le_bytes());
    head.extend([0u8; 24]);
    m.write_bytes(BMI, &head);
}

/// Qt 5 pipeline A: `GetIconInfo` -> `GetObjectW(hbmColor)` -> 32-bit
/// `GetDIBits` on `hbmColor`, falling back to `hbmMask` when every pixel's
/// alpha is 0 (`icon2934.c` `qt5_dibits_pipeline`).
fn qt5_dibits(ctx: &ApiContext, m: &mut Sparse, icon: u32) -> (i32, i32, u16, bool, Vec<u32>) {
    assert_eq!(call(ctx, m, "USER32.dll", "GetIconInfo", &[icon, INFO]), 1);
    let ptr = m.1;
    let at = if ptr == 8 { 16 } else { 12 };
    let mask = m.read_ptr(INFO + at).unwrap() as u32;
    let colour = m.read_ptr(INFO + at + ptr).unwrap() as u32;
    let bm_size = if ptr == 8 { 32 } else { 24 };
    assert_eq!(call(ctx, m, "GDI32.dll", "GetObjectW", &[colour, bm_size, BM]), bm_size);
    let (w, h) = (m.read_u32(BM + 4).unwrap() as i32, m.read_u32(BM + 8).unwrap() as i32);
    let bpp = u16::from_le_bytes(m.read_bytes(BM + 18, 2).unwrap().try_into().unwrap());
    let dc = call(ctx, m, "USER32.dll", "GetDC", &[0]);
    write_bmi32(m, w, h);
    assert_eq!(call(ctx, m, "GDI32.dll", "GetDIBits", &[dc, colour, 0, h as u32, IMG_BITS, BMI, 0]), h as u32);
    let count = (w * h) as usize;
    let mut pixels: Vec<u32> = (0..count).map(|i| m.read_u32(IMG_BITS + 4 * i as u32).unwrap()).collect();
    let found_alpha = pixels.iter().any(|&p| p >> 24 != 0);
    if !found_alpha {
        assert_eq!(call(ctx, m, "GDI32.dll", "GetDIBits", &[dc, mask, 0, h as u32, MSK_BITS, BMI, 0]), h as u32);
        for (i, p) in pixels.iter_mut().enumerate() {
            let m_px = m.read_u32(MSK_BITS + 4 * i as u32).unwrap();
            if (m_px >> 16) & 0xFF != 0 {
                *p = 0;
            } else {
                *p |= 0xFF00_0000;
            }
        }
    }
    call(ctx, m, "GDI32.dll", "DeleteObject", &[mask]);
    call(ctx, m, "GDI32.dll", "DeleteObject", &[colour]);
    call(ctx, m, "USER32.dll", "ReleaseDC", &[0, dc]);
    (w, h, bpp, found_alpha, pixels)
}

/// Qt 5 pipeline B: `GetIconInfo` -> `CreateDIBSection` -> `DrawIconEx`
/// (`DI_NORMAL`, then `DI_MASK` if no alpha) -> `GetDIBits` (`icon2934.c`
/// `qt5_drawiconex_pipeline`, matching blog #383's trace).
fn qt5_drawex(ctx: &ApiContext, m: &mut Sparse, icon: u32) -> (i32, i32, bool, Vec<u32>) {
    assert_eq!(call(ctx, m, "USER32.dll", "GetIconInfo", &[icon, INFO]), 1);
    let (w, h) = (m.read_u32(INFO + 4).unwrap() as i32 * 2, m.read_u32(INFO + 8).unwrap() as i32 * 2);
    let ptr = m.1;
    let at = if ptr == 8 { 16 } else { 12 };
    let mask = m.read_ptr(INFO + at).unwrap() as u32;
    let colour = m.read_ptr(INFO + at + ptr).unwrap() as u32;
    call(ctx, m, "GDI32.dll", "DeleteObject", &[mask]);
    if colour != 0 {
        call(ctx, m, "GDI32.dll", "DeleteObject", &[colour]);
    }
    let screen = call(ctx, m, "USER32.dll", "GetDC", &[0]);
    let hdc = call(ctx, m, "GDI32.dll", "CreateCompatibleDC", &[screen]);
    write_bmi32(m, w, h);
    let sec = call(ctx, m, "GDI32.dll", "CreateDIBSection", &[hdc, BMI, 0, OUT_PTR, 0, 0]);
    let old = call(ctx, m, "GDI32.dll", "SelectObject", &[hdc, sec]);
    assert_eq!(call(ctx, m, "USER32.dll", "DrawIconEx", &[hdc, 0, 0, icon, w as u32, h as u32, 0, 0, 3]), 1);
    assert_eq!(call(ctx, m, "GDI32.dll", "GetDIBits", &[hdc, sec, 0, h as u32, IMG_BITS, BMI, 0]), h as u32);
    let count = (w * h) as usize;
    let mut pixels: Vec<u32> = (0..count).map(|i| m.read_u32(IMG_BITS + 4 * i as u32).unwrap()).collect();
    let found_alpha = pixels.iter().any(|&p| p >> 24 != 0);
    if !found_alpha {
        assert_eq!(call(ctx, m, "USER32.dll", "DrawIconEx", &[hdc, 0, 0, icon, w as u32, h as u32, 0, 0, 1]), 1);
        assert_eq!(call(ctx, m, "GDI32.dll", "GetDIBits", &[hdc, sec, 0, h as u32, MSK_BITS, BMI, 0]), h as u32);
        for (i, p) in pixels.iter_mut().enumerate() {
            let m_px = m.read_u32(MSK_BITS + 4 * i as u32).unwrap();
            if (m_px >> 16) & 0xFF != 0 {
                *p = 0;
            } else {
                *p |= 0xFF00_0000;
            }
        }
    }
    call(ctx, m, "GDI32.dll", "SelectObject", &[hdc, old]);
    call(ctx, m, "GDI32.dll", "DeleteObject", &[sec]);
    call(ctx, m, "GDI32.dll", "DeleteDC", &[hdc]);
    call(ctx, m, "USER32.dll", "ReleaseDC", &[0, screen]);
    (w, h, found_alpha, pixels)
}

#[test]
fn qt5_icon_pipelines_give_clear_corners_and_smooth_edges_for_question_and_masked_icons() {
    for (system_dpi, want_side) in [(96u32, 32i32), (120, 40)] {
        dpi::set_system_dpi(system_dpi);
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = Sparse::new(8);
        if system_dpi != 96 {
            ctx.shared.borrow_mut().gui.ext.get_mut::<dpi::ProcessDpi>().set_aware();
        }

        // 1. IDI_QUESTION (LMMS 1.2.2 x64): 32-bit smooth alpha, clear corners.
        let q = call(&ctx, &mut m, "USER32.dll", "LoadIconW", &[0, 32514]);
        let (w, h, bpp, found_a, px_a) = qt5_dibits(&ctx, &mut m, q);
        assert_eq!((w, h, bpp, found_a), (want_side, want_side, 32, true));
        assert_eq!(px_a[0] >> 24, 0, "dibits corner alpha 0 at {system_dpi} DPI");
        assert_eq!(px_a[((h / 2) * w + w / 2) as usize] >> 24, 255, "dibits centre opaque");
        assert!(px_a.iter().any(|&p| (1..=254).contains(&(p >> 24))), "dibits smooth edge");

        let (w2, h2, found_b, px_b) = qt5_drawex(&ctx, &mut m, q);
        assert_eq!((w2, h2, found_b), (want_side, want_side, true));
        assert_eq!(px_b[0] >> 24, 0, "drawex corner alpha 0 at {system_dpi} DPI");
        assert_eq!(px_b[((h2 / 2) * w2 + w2 / 2) as usize] >> 24, 255, "drawex centre opaque");
        assert!(px_b.iter().any(|&p| (1..=254).contains(&(p >> 24))), "drawex smooth edge");

        // 2. ShellIcon (image-only icon in gui.icons, no KeptIconPlanes):
        // GetIconInfo gives 32-bpp colour (alpha 0) + 1-bpp mask, and
        // DrawIconEx(DI_MASK) draws its mask instead of ignoring DI_MASK!
        let folder = ctx.shared.borrow_mut().alloc_user_handle();
        ctx.shared.borrow_mut().gui.icons.insert(folder, crate::win32::icon::shell_icon(crate::win32::icon::ShellIcon::Folder));
        let (fw, fh, fbpp, f_alpha, f_px) = qt5_dibits(&ctx, &mut m, folder);
        assert_eq!((fw, fh, fbpp, f_alpha), (32, 32, 32, false));
        assert_eq!(f_px[0] >> 24, 0, "folder corner clear via GetDIBits");
        assert_eq!(f_px[16 * 32 + 16] >> 24, 255, "folder interior opaque via GetDIBits");

        let (_, _, f_alpha_b, f_px_b) = qt5_drawex(&ctx, &mut m, folder);
        assert!(!f_alpha_b);
        assert_eq!(f_px_b[0] >> 24, 0, "folder corner clear via DrawIconEx(DI_MASK)");
        assert_eq!(f_px_b[16 * 32 + 16] >> 24, 255, "folder interior opaque via DrawIconEx(DI_MASK)");

        // 3. 4-bpp non-alpha icon via CreateIconFromResourceEx:
        let mut dib = vec![0u8; 40 + 64 + 128 + 64];
        dib[..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&16i32.to_le_bytes());
        dib[8..12].copy_from_slice(&32i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&4u16.to_le_bytes());
        dib[40 + 4..40 + 7].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
        for y in 0..16usize {
            for x in 0..16usize {
                let row = 15 - y;
                if !(3..13).contains(&x) || !(3..13).contains(&y) {
                    dib[40 + 64 + 128 + row * 4 + x / 8] |= 0x80 >> (x % 8);
                } else {
                    dib[40 + 64 + row * 8 + x / 2] |= if x & 1 == 1 { 1 } else { 0x10 };
                }
            }
        }
        m.write_bytes(BYTES, &dib);
        let pal4 = call(&ctx, &mut m, "USER32.dll", "CreateIconFromResourceEx", &[BYTES, dib.len() as u32, 1, 0x0003_0000, 0, 0, 0]);
        let (_, _, p_bpp, p_alpha, p_px) = qt5_dibits(&ctx, &mut m, pal4);
        assert_eq!((p_bpp, p_alpha, p_px[0] >> 24, p_px[8 * 16 + 8] >> 24), (32, false, 0, 255));
        let (_, _, p_alpha_b, p_px_b) = qt5_drawex(&ctx, &mut m, pal4);
        assert_eq!((p_alpha_b, p_px_b[0] >> 24, p_px_b[8 * 16 + 8] >> 24), (false, 0, 255));
    }
    dpi::set_system_dpi(dpi::BASE_DPI);
}
