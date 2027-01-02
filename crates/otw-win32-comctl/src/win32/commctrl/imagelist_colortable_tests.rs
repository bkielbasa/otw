//! Indexed image lists (4-bit and 8-bit), ordinal 390
//! (`ImageList_SetColorTable`), and comctl32 version 5 vs 6 creation flags
//! (#2564), measured on Windows Server 2022 and 2025, x86 and x64
//! (`scripts/windows-oracle/cc2263.c` run 52385457310 and
//! `scripts/windows-oracle/il2564.c` run 53270603038).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{High, Sparse};

const BMI: u32 = 0x1_0000;
const BITS_OUT: u32 = 0x1_0500;
const MASK_BITS: u32 = 0x1_0600;
const ICON_INFO: u32 = 0x1_0700;
const CLSID_VA: u32 = 0x1_0800;
const IID_VA: u32 = 0x1_0820;
const OUT_PTR: u32 = 0x1_0840;

const CLSID_IMAGE_LIST: [u8; 16] = [0xA2, 0x6B, 0x47, 0x7C, 0xB1, 0x02, 0xF4, 0x48, 0x80, 0x48, 0xB2, 0x46, 0x19, 0xDD, 0xC0, 0x58];
const IID_IIMAGELIST2: [u8; 16] = [0x83, 0x9D, 0x2B, 0x19, 0xFC, 0x50, 0x7B, 0x45, 0x90, 0xA0, 0x2B, 0x82, 0xA8, 0xB5, 0xDA, 0xE1];

struct Harness {
    ctx: ApiContext,
    memory: Box<dyn GuestMemory>,
    x64: bool,
    next: u64,
    dc: u32,
    canvas: u32,
}

impl Harness {
    fn new(x64: bool, v6: bool) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.uxtheme.themed = v6;
        }
        let memory: Box<dyn GuestMemory> = if x64 { Box::new(High::new()) } else { Box::new(Sparse::new(4)) };
        let base = if x64 { 0x2_4000_0000 } else { 0x2_0000 };
        let mut h = Self { ctx, memory, x64, next: base, dc: 0, canvas: 0 };
        h.dc = h.gdi("CreateCompatibleDC", &[0]);
        h.canvas = h.gdi("CreateBitmap", &[16, 1, 1, 32, 0]);
        h.gdi("SelectObject", &[h.dc, h.canvas]);
        h
    }

    fn put(&mut self, bytes: &[u8]) -> u64 {
        let at = self.next;
        self.next += (bytes.len() as u64 + 16) & !7;
        self.memory.write_bytes_at(at, bytes).unwrap();
        at
    }

    fn gdi(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(&self.ctx, &mut *self.memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
    }

    fn user(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(&self.ctx, &mut *self.memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
    }

    fn comctl(&mut self, import: &ImportName, args: &[u64]) -> u64 {
        let args: Vec<u64> = args.iter().map(|&a| if self.x64 { a } else { a & 0xFFFF_FFFF }).collect();
        let out = SystemCalls::call(&self.ctx, &mut *self.memory, "COMCTL32.dll", import, &Args::from_wide(&args, self.x64), 0).unwrap();
        if self.x64 { out.wide.unwrap_or(out.value.into()) } else { out.value.into() }
    }

    fn named(&mut self, name: &str, args: &[u64]) -> u32 {
        self.comctl(&ImportName::ByName(name.into()), args) as u32
    }

    fn set_table(&mut self, list: u32, first: i32, count: i32, quads: u64) -> i32 {
        self.comctl(&ImportName::Ordinal(390), &[u64::from(list), i64::from(first) as u64, i64::from(count) as u64, quads]) as i32
    }

    fn ramp_table(&mut self, list: u32, count: i32, blue: u8) -> i32 {
        let quads: Vec<u8> = (0..=255u8).flat_map(|k| [blue, 255 - k, k, 0x77]).collect();
        let va = self.put(&quads);
        self.set_table(list, 0, count, va)
    }

    fn row_dib32(&mut self, pixels: &[u32], with_alpha: bool) -> u32 {
        let w = pixels.len() as u32;
        let mut bmi: Vec<u8> = [40u32, w, (-1i32) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
        bmi.extend(1u16.to_le_bytes());
        bmi.extend(32u16.to_le_bytes());
        bmi.extend([0u8; 24]);
        self.memory.write_bytes(BMI, &bmi).unwrap();
        self.memory.write_bytes(BITS_OUT, &[0; 8]).unwrap();
        let section = self.gdi("CreateDIBSection", &[0, BMI, 0, BITS_OUT, 0, 0]);
        let bits = if self.x64 { self.memory.read_u64(BITS_OUT).unwrap() as u32 } else { self.memory.read_u32(BITS_OUT).unwrap() };
        for (i, &p) in pixels.iter().enumerate() {
            let v = if with_alpha { p } else { p & 0xFF_FFFF };
            self.memory.write_u32(bits + 4 * i as u32, v).unwrap();
        }
        section
    }

    fn draw_row(&mut self, list: u32, index: u32, w: u32, style: u32) -> Vec<u32> {
        {
            let mut shared = self.ctx.shared.borrow_mut();
            if let Some(gdi::GdiObject::Bitmap(bmp)) = shared.gdi.objects.get_mut(&self.canvas) {
                bmp.surface.pixels.fill(0x00AB_CDEF);
            }
        }
        let dc = u64::from(self.dc);
        assert_eq!(self.named("ImageList_DrawEx", &[u64::from(list), u64::from(index), dc, 0, 0, u64::from(w), 1, u64::from(CLR_NONE), u64::from(CLR_NONE), u64::from(style)]), 1);
        let shared = self.ctx.shared.borrow();
        let surface = shared.gdi.bitmap_surface(self.canvas).unwrap();
        (0..w as i32).map(|x| surface.get(x, 0).unwrap() & 0xFF_FFFF).collect()
    }
}

/// il2564.c "flags": both versions accept only depths {0, 4, 8, 16, 24, 32,
/// 0xFE} and positive dimensions; version 5 accepts upper bits 0x0100,
/// 0x0800 and 0x2000 alone, while version 6 adds 0x8000, 0x10000, 0x20000
/// and 0x40000. IImageList2::Initialize returns E_INVALIDARG for unknown
/// flag bits and E_OUTOFMEMORY for unknown depths.
#[test]
fn version_5_and_6_accept_only_their_own_creation_flags() {
    for x64 in [false, true] {
        for v6 in [false, true] {
            let mut h = Harness::new(x64, v6);
            for d in (0u32..=255).step_by(2) {
                let valid_depth = matches!(d, 0 | 4 | 8 | 0x10 | 0x18 | 0x20 | 0xFE);
                let list = h.named("ImageList_Create", &[4, 1, u64::from(d | 1), 1, 1]);
                assert_eq!(list != 0, valid_depth, "v6={v6} x64={x64} depth {d:#x}");
                if list != 0 {
                    let expected = if d == 0 { 5 } else { d | 1 };
                    assert_eq!(h.named("ImageList_GetFlags", &[u64::from(list)]), expected);
                    h.named("ImageList_Destroy", &[u64::from(list)]);
                }
            }
            for bit in 8..32u32 {
                let flag = 1u32 << bit;
                let valid = matches!(bit, 8 | 11 | 13) || (v6 && matches!(bit, 15..=18));
                let list = h.named("ImageList_Create", &[4, 1, u64::from(flag | 0x21), 1, 1]);
                assert_eq!(list != 0, valid, "v6={v6} x64={x64} bit {bit} ({flag:#x})");
                if list != 0 {
                    assert_eq!(h.named("ImageList_GetFlags", &[u64::from(list)]), flag | 0x21);
                    h.named("ImageList_Destroy", &[u64::from(list)]);
                }
            }
            for (cx, cy) in [(0i32, 16i32), (16, 0), (0, 0), (-1, 16), (16, -1)] {
                assert_eq!(h.named("ImageList_Create", &[cx as u32 as u64, cy as u32 as u64, 0x21, 1, 1]), 0, "dim {cx}x{cy}");
            }
        }
        // IImageList2::Initialize (comctl32 6).
        let mut h = Harness::new(x64, true);
        h.memory.write_bytes(CLSID_VA, &CLSID_IMAGE_LIST).unwrap();
        h.memory.write_bytes(IID_VA, &IID_IIMAGELIST2).unwrap();
        for (flags, want_hr) in [(0x8021u64, 0u32), (0x4_0001, 0), (0x8_0021, 0x8007_0057), (0x4021, 0x8007_0057), (0x02, 0x8007_000E)] {
            h.memory.write_bytes(OUT_PTR, &[0; 8]).unwrap();
            assert_eq!(h.named("ImageList_CoCreateInstance", &[CLSID_VA.into(), 0, IID_VA.into(), OUT_PTR.into()]), 0);
            let obj = h.memory.read_ptr_at(OUT_PTR.into()).unwrap();
            let hr = h.named("OTW_IL_Initialize", &[obj, 4, 1, flags, 1, 1]);
            assert_eq!(hr, want_hr, "Initialize({flags:#x})");
            h.named("OTW_IL_Release", &[obj]);
        }
    }
}

/// il2564.c: ordinal 390 bounds, tie-breaking, source 8-bit DIB palette,
/// and recolouring existing images across Add, AddMasked, Replace,
/// ReplaceIcon, GetIcon, Duplicate, Copy, Merge, streams, SetIconSize and
/// SetImageCount.
#[test]
fn ordinal_390_recolours_existing_images_across_list_operations() {
    for x64 in [false, true] {
        for v6 in [false, true] {
            let mut h = Harness::new(x64, v6);

            // Bounds and invalid arguments.
            let l8 = h.named("ImageList_Create", &[4, 1, 8, 1, 1]);
            let l4 = h.named("ImageList_Create", &[4, 1, 4, 1, 1]);
            let l16 = h.named("ImageList_Create", &[4, 1, 0x10, 1, 1]);
            let lddb = h.named("ImageList_Create", &[4, 1, 0xFE, 1, 1]);
            let q = h.put(&[0u8; 32]);
            assert_eq!(h.set_table(0, 0, 4, q), -1);
            assert_eq!(h.set_table(l16, 0, 4, q), 0);
            assert_eq!(h.set_table(lddb, 0, 4, q), 0);
            assert_eq!(h.set_table(l8, 256, 4, q), 0);
            assert_eq!(h.set_table(l8, -1, 4, q), 0);
            assert_eq!(h.set_table(l8, 0, -1, q), 0);
            assert_eq!(h.set_table(l8, 254, 4, q), 2);
            assert_eq!(h.set_table(l8, 0, 0, 0), 0);
            assert_eq!(h.set_table(l8, 0, 4, 0), 0);
            assert_eq!(h.set_table(l4, 16, 4, q), 0);
            assert_eq!(h.set_table(l4, 14, 4, q), 2);

            // Tie-breaking: first equally near entry wins ([2, 2, 5, 2]).
            let mut tie_quads = vec![255u8; 64];
            for (idx, r) in [(2usize, 10u8), (5, 20), (9, 20), (12, 10)] {
                tie_quads[idx * 4..idx * 4 + 4].copy_from_slice(&[0, 0, r, 0]);
            }
            let tie_va = h.put(&tie_quads);
            let lt = h.named("ImageList_Create", &[4, 1, 4, 1, 1]);
            assert_eq!(h.set_table(lt, 0, 16, tie_va), 16);
            let b = h.row_dib32(&[0x0F0000, 0x0A0000, 0x140000, 0x0E0000], false);
            h.named("ImageList_Add", &[lt.into(), b.into(), 0]);
            assert_eq!(h.draw_row(lt, 0, 4, 0), [0x0A0000, 0x0A0000, 0x140000, 0x0A0000]);
            assert_eq!(h.ramp_table(lt, 16, 0x44), 16);
            assert_eq!(h.draw_row(lt, 0, 4, 0), [0x02FD44, 0x02FD44, 0x05FA44, 0x02FD44]);

            // Source 8-bit DIB section with its own colour table on an empty list.
            let ldib = h.named("ImageList_Create", &[2, 1, 8, 1, 1]);
            let mut bmi8: Vec<u8> = [40u32, 2, (-1i32) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
            bmi8.extend(1u16.to_le_bytes());
            bmi8.extend(8u16.to_le_bytes());
            bmi8.extend([0u8; 24]);
            let mut pal8 = vec![0u8; 1024];
            pal8[7 * 4..7 * 4 + 4].copy_from_slice(&[10, 0, 200, 0]);
            pal8[9 * 4..9 * 4 + 4].copy_from_slice(&[0, 200, 0, 0]);
            bmi8.extend_from_slice(&pal8);
            h.memory.write_bytes(BMI, &bmi8).unwrap();
            h.memory.write_bytes(BITS_OUT, &[0; 8]).unwrap();
            let dib8 = h.gdi("CreateDIBSection", &[0, BMI, 0, BITS_OUT, 0, 0]);
            let bits8 = if x64 { h.memory.read_u64(BITS_OUT).unwrap() as u32 } else { h.memory.read_u32(BITS_OUT).unwrap() };
            h.memory.write_bytes(bits8, &[7, 9, 0, 0]).unwrap();
            h.named("ImageList_Add", &[ldib.into(), dib8.into(), 0]);
            assert_eq!(h.draw_row(ldib, 0, 2, 0), [0xC8000A, 0x00C800]);
            assert_eq!(h.ramp_table(ldib, 256, 0x63), 256);
            assert_eq!(h.draw_row(ldib, 0, 2, 0), [0x07F863, 0x09F663]);

            // Add, AddMasked, Replace, ReplaceIcon, GetIcon, Duplicate, Copy, Merge, Stream, SetIconSize.
            let lm = h.named("ImageList_Create", &[4, 1, (8 | ILC_MASK).into(), 1, 1]);
            let src = h.row_dib32(&[0xFF00FF, 0xFE00FE, 0xC8000A, 0x000000], false);
            h.memory.write_bytes(MASK_BITS, &[0x80, 0, 0, 0]).unwrap();
            let mask = h.gdi("CreateBitmap", &[4, 1, 1, 1, MASK_BITS]);
            // Image 0: AddMasked(key = RGB(255, 0, 255) = 0x00FF00FF).
            h.named("ImageList_AddMasked", &[lm.into(), src.into(), 0x00FF_00FF]);
            // Image 1: Add with explicit mask.
            h.named("ImageList_Add", &[lm.into(), src.into(), mask.into()]);
            // Image 2: Add then Replace before 390.
            h.named("ImageList_Add", &[lm.into(), src.into(), mask.into()]);
            let rep = h.row_dib32(&[0xC8280A, 0x00FF00, 0x0000FF, 0xFFFFFF], false);
            h.named("ImageList_Replace", &[lm.into(), 2, rep.into(), mask.into()]);
            // Image 3: ReplaceIcon before 390.
            let ic_col = h.row_dib32(&[0x000000, 0xCC0000, 0x00FF00, 0xFF00FF], false);
            h.memory.write_bytes(MASK_BITS, &[0x10, 0, 0, 0]).unwrap();
            let ic_msk = h.gdi("CreateBitmap", &[4, 1, 1, 1, MASK_BITS]);
            let ii_bytes: Vec<u8> = if x64 {
                [1u32, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()).chain([u64::from(ic_msk), u64::from(ic_col)].iter().flat_map(|v| v.to_le_bytes())).collect()
            } else {
                [1u32, 0, 0, ic_msk, ic_col].iter().flat_map(|v| v.to_le_bytes()).collect()
            };
            h.memory.write_bytes(ICON_INFO, &ii_bytes).unwrap();
            let icon = h.user("CreateIconIndirect", &[ICON_INFO]);
            h.named("ImageList_ReplaceIcon", &[lm.into(), u32::MAX.into(), icon.into()]);

            assert_eq!(h.draw_row(lm, 0, 4, 0), [0xABCDEF, 0xFF00FF, 0xCC0000, 0x000000]);
            assert_eq!(h.draw_row(lm, 2, 4, 0), [0xABCDEF, 0x00FF00, 0x0000FF, 0xFFFFFF]);
            assert_eq!(h.draw_row(lm, 3, 4, 0), [0x000000, 0xCC0000, 0x00FF00, 0xABCDEF]);
            let icon_before = h.named("ImageList_GetIcon", &[lm.into(), 0, 0]);

            // Recolour with 390: entry k -> RGB(k, 255 - k, 0x55).
            assert_eq!(h.ramp_table(lm, 256, 0x55), 256);
            assert_eq!(h.draw_row(lm, 0, 4, 0), [0xABCDEF, 0xFD0255, 0x20DF55, 0x00FF55]);
            assert_eq!(h.draw_row(lm, 0, 4, 0x20), [0x00FF55, 0xFD0255, 0x20DF55, 0x00FF55], "ILD_IMAGE draws entry 0");
            assert_eq!(h.draw_row(lm, 1, 4, 0), [0xABCDEF, 0xFD0255, 0x20DF55, 0x00FF55]);
            assert_eq!(h.draw_row(lm, 2, 4, 0), [0xABCDEF, 0xFA0555, 0xFC0355, 0xFF0055]);
            assert_eq!(h.draw_row(lm, 3, 4, 0), [0x00FF55, 0x20DF55, 0xFA0555, 0xABCDEF]);

            let icon_after = h.named("ImageList_GetIcon", &[lm.into(), 0, 0]);
            {
                let shared = h.ctx.shared.borrow();
                assert_eq!(shared.gui.icons[&icon_before].large.pixels, [None, Some(0xFF00FF), Some(0xCC0000), Some(0x000000)]);
                assert_eq!(shared.gui.icons[&icon_after].large.pixels, [None, Some(0xFD0255), Some(0x20DF55), Some(0x00FF55)]);
            }

            // Duplicate, Copy (swap), Merge.
            let dup = h.named("ImageList_Duplicate", &[lm.into()]);
            if v6 {
                assert_eq!(h.draw_row(dup, 0, 4, 0), [0xABCDEF, 0xFF0066, 0x33CC66, 0x00FF66]);
                assert_eq!(h.ramp_table(dup, 256, 0x22), 256);
                assert_eq!(h.draw_row(dup, 0, 4, 0), [0xABCDEF, 0x649B22, 0x778822, 0x7B8422]);
            } else {
                assert_eq!(h.draw_row(dup, 0, 4, 0), [0xABCDEF, 0xFD0255, 0x20DF55, 0x00FF55]);
                assert_eq!(h.ramp_table(dup, 256, 0x22), 256);
                assert_eq!(h.draw_row(dup, 0, 4, 0), [0xABCDEF, 0xFD0222, 0x20DF22, 0x00FF22]);
            }
            assert_eq!(h.draw_row(lm, 0, 4, 0), [0xABCDEF, 0xFD0255, 0x20DF55, 0x00FF55], "original untouched");

            assert_eq!(h.named("ImageList_Copy", &[dup.into(), 0, dup.into(), 2, 1]), 1);
            assert_eq!(h.ramp_table(dup, 256, 0x33), 256);
            if v6 {
                assert_eq!(h.draw_row(dup, 0, 4, 0), [0xABCDEF, 0x649B33, 0x649B33, 0x649B33]);
                assert_eq!(h.draw_row(dup, 2, 4, 0), [0xABCDEF, 0x649B33, 0x778833, 0x7B8433]);
            } else {
                assert_eq!(h.draw_row(dup, 0, 4, 0), [0xABCDEF, 0xFA0533, 0xFC0333, 0xFF0033]);
                assert_eq!(h.draw_row(dup, 2, 4, 0), [0xABCDEF, 0xFD0233, 0x20DF33, 0x00FF33]);
            }

            let mrg = h.named("ImageList_Merge", &[lm.into(), 0, lm.into(), 1, 0, 0]);
            assert_eq!(h.named("ImageList_GetFlags", &[mrg.into()]), 9);
            assert_eq!(h.draw_row(mrg, 0, 4, 0), [0xABCDEF, 0xFF0066, 0x33CC66, 0x00FF66]);
            assert_eq!(h.ramp_table(mrg, 256, 0x77), 256);
            assert_eq!(h.draw_row(mrg, 0, 4, 0), [0xABCDEF, 0x649B77, 0x778877, 0x7B8477]);

            // Stream encode & decode preserves both custom colour table and exact indices.
            for ver in [crate::win32::imagelist_stream::VERSION_DOWNLEVEL, crate::win32::imagelist_stream::VERSION_NORMAL] {
                let encoded = {
                    let shared = h.ctx.shared.borrow();
                    crate::win32::imagelist_stream::encode(&shared.ext.get::<ImageLists>()[&lm], ver).unwrap()
                };
                let mut at = 0usize;
                let decoded = crate::win32::imagelist_stream::decode(&mut |n| {
                    let end = (at + n).min(encoded.len());
                    let out = encoded[at..end].to_vec();
                    at = end;
                    (out.len() == n).then_some(out)
                })
                .unwrap();
                let rd = add_image_list(&h.ctx, &mut *h.memory, decoded);
                assert_eq!(h.draw_row(rd, 0, 4, 0), [0xABCDEF, 0xFD0255, 0x20DF55, 0x00FF55]);
                assert_eq!(h.draw_row(rd, 2, 4, 0), [0xABCDEF, 0xFA0555, 0xFC0355, 0xFF0055]);
                assert_eq!(h.ramp_table(rd, 256, 0x88), 256);
                assert_eq!(h.draw_row(rd, 0, 4, 0), [0xABCDEF, 0xFD0288, 0x20DF88, 0x00FF88]);
                assert_eq!(h.draw_row(rd, 2, 4, 0), [0xABCDEF, 0xFA0588, 0xFC0388, 0xFF0088]);
            }

            // SetIconSize: v6 resets to default table; v5 keeps custom table.
            assert_eq!(h.named("ImageList_SetIconSize", &[lm.into(), 2, 1]), 1);
            let two = h.row_dib32(&[0x649663, 0x649663], false);
            h.named("ImageList_Add", &[lm.into(), two.into(), 0]);
            if v6 {
                assert_eq!(h.draw_row(lm, 0, 2, 0), [0x669966, 0x669966]);
            } else {
                assert_eq!(h.draw_row(lm, 0, 2, 0), [0x679855, 0x679855]);
            }

            // Unmasked SetImageCount fills with index 0, which recolours on 390.
            let lu = h.named("ImageList_Create", &[2, 1, 8, 1, 1]);
            assert_eq!(h.named("ImageList_SetImageCount", &[lu.into(), 1]), 1);
            assert_eq!(h.draw_row(lu, 0, 2, 0), [0x000000, 0x000000]);
            assert_eq!(h.ramp_table(lu, 256, 0x42), 256);
            assert_eq!(h.draw_row(lu, 0, 2, 0), [0x00FF42, 0x00FF42]);

            // Default ILC_COLOR (0) is 4-bit VGA and recolours existing images.
            let l0 = h.named("ImageList_Create", &[2, 1, 0, 1, 1]);
            let b0 = h.row_dib32(&[0xC8000A, 0x0000FF], false);
            h.named("ImageList_Add", &[l0.into(), b0.into(), 0]);
            assert_eq!(h.draw_row(l0, 0, 2, 0), [0xFF0000, 0x0000FF]);
            assert_eq!(h.ramp_table(l0, 16, 0x63), 16);
            assert_eq!(h.draw_row(l0, 0, 2, 0), [0x09F663, 0x0CF363]);
        }
    }
    // Reflected ListImage reverses kept palette indices row by row.
    let mut list = ImageList::new(3, 1, 8, 1, 1);
    list.push(vec![IconImage { width: 3, height: 1, pixels: vec![Some(0x000000), Some(0xCC0000), Some(0xFFFFFF)] }]);
    assert_eq!(list.images[0].indices.as_deref(), Some(&[0, 32, 255][..]));
    assert_eq!(list.images[0].reflected().indices.as_deref(), Some(&[255, 32, 0][..]));
}
