//! The GDI32 calls.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
) -> Option<ApiOutcome> {
    let name = name_of(name)?;
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let a = |i: usize| args[i] as i32;
    // A pointer argument whole: a 64-bit program's may be above 4 GiB
    // (#2028).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);

    match name {
        // ── DC lifetime ──
        "CreateCompatibleDC" => {
            let handle = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Memory);
            ok(handle)
        }
        "CreateDCA" | "CreateICA" => {
            let ic = name == "CreateICA";
            let driver = read_cstr_at(memory, arg(0)).to_ascii_uppercase();
            let device = read_cstr_at(memory, arg(1)).to_ascii_uppercase();
            // The whole screen by the driver "DISPLAY", or a monitor by
            // its device name in either place (\\.\DISPLAY1, as
            // GetMonitorInfo gives it; the second one's counts first:
            // monitordc2697, #2697).
            let monitor = |name: &[u8]| name == b"\\\\.\\DISPLAY1";
            let path = |name: &[u8]| name.starts_with(b"\\\\.\\");
            let one_monitor = monitor(&device) || (!path(&device) && monitor(&driver));
            let target =
                if one_monitor || (!path(&device) && driver == b"DISPLAY") {
                    DcTarget::Screen
                } else if printer::is_printer(&String::from_utf8_lossy(&device)) {
                    // The one printer (#644): a DC with no surface, for the
                    // page its DEVMODE asks for.
                    // (The DEVMODE whole, #2126.)
                    let devmode = arg(3);
                    let page = if devmode != 0 {
                        let wide = printer::is_wide(memory, devmode);
                        printer::read_devmode(memory, devmode, wide, printer::Page::default())
                    } else {
                        printer::Page::default()
                    };
                    let mut shared = ctx.shared.borrow_mut();
                    let handle = shared.gdi.new_dc(DcTarget::Info);
                    if let Some(dc) = shared.gdi.dcs.get_mut(&handle) {
                        dc.ic = ic;
                    }
                    shared.gdi.printers.insert(handle, page);
                    return ok(handle);
                } else {
                    // No other printers are installed: a second name that
                    // is none is ERROR_INVALID_PRINTER_NAME, unless
                    // either name is a device's path.
                    // (The whole pointer's 0, #2123.)
                    if arg(1) != 0 && !path(&driver) && !path(&device) {
                        ctx.shared.borrow_mut().last_error = 1801;
                    }
                    return ok(0);
                };
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.gdi.new_dc(target);
            if let Some(dc) = shared.gdi.dcs.get_mut(&handle) {
                dc.ic = ic;
                dc.monitor = one_monitor;
            }
            ok(handle)
        }
        "DeleteDC" => {
            ctx.shared.borrow_mut().gdi.printers.remove(&args[0]);
            let removed = {
                let mut shared = ctx.shared.borrow_mut();
                let shared = &mut *shared;
                let removed = shared.gdi.dcs.remove(&args[0]).is_some();
                shared.gdi.free_orphan_bits(&shared.heap);
                removed
            };
            // (A deleted section on a file mapping it held: its view, #1367.)
            dib_view::release(ctx, memory);
            ok(removed as u32)
        }
        "SaveDC" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.gdi.dcs.get_mut(&args[0]) {
                Some(dc) => {
                    dc.saved.push(dc.attrs.clone());
                    let depth = dc.saved.len() as u32;
                    drop(shared);
                    ok(depth)
                }
                None => ok(0),
            }
        }
        "RestoreDC" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.gdi.dcs.get_mut(&args[0]) {
                Some(dc) => {
                    let level = a(1);
                    let target_len = if level < 0 {
                        dc.saved.len() as i32 + level
                    } else {
                        level - 1
                    };
                    if target_len < 0 || target_len as usize >= dc.saved.len() {
                        return ok(0);
                    }
                    dc.saved.truncate(target_len as usize + 1);
                    if let Some(attrs) = dc.saved.pop() {
                        dc.attrs = attrs;
                    }
                    mirror::refresh(&mut shared, args[0]);
                    {
                        let s = &mut *shared;
                        s.gdi.free_orphan_bits(&s.heap);
                    }
                    // (A deleted section on a file mapping put back: its
                    // view, #1367.)
                    drop(shared);
                    dib_view::release(ctx, memory);
                    ok(1)
                }
                None => ok(0),
            }
        }

        // ── Objects ──
        "GetStockObject" => {
            let index = args[0];
            // 18 and 19: DC_BRUSH and DC_PEN.
            if index <= 19 && index != 9 {
                ok(STOCK_BASE + index * 4)
            } else {
                ok(0)
            }
        }
        "CreatePen" | "CreatePenIndirect" => {
            let (style, width, color) = if name == "CreatePen" {
                (args[0], a(1), args[2])
            } else {
                (memory.read_u32_at(arg(0)).unwrap_or(0), memory.read_u32_at(arg(0) + 4).unwrap_or(1) as i32, memory.read_u32_at(arg(0) + 12).unwrap_or(0))
            };
            ok(create_pen(ctx, style, width, color))
        }
        "ExtCreatePen" => ok(ext_create_pen(ctx, memory, args)),
        "CreateSolidBrush" => {
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Brush(Brush::Solid(args[0])));
            ok(handle)
        }
        "CreateHatchBrush" => {
            let brush = log_brush(ctx, memory, 2, args[1], u64::from(args[0]));
            ok(brush.map_or(0, |(_, _, brush)| ctx.shared.borrow_mut().gdi.insert(GdiObject::Brush(brush))))
        }
        "CreateBrushIndirect" => {
            let style = memory.read_u32_at(arg(0)).unwrap_or(0);
            let color = memory.read_u32_at(arg(0) + 4).unwrap_or(0);
            let hatch = memory.read_ptr_at(arg(0) + 8).unwrap_or(0);
            let brush = if style == 1 { Some(Brush::Null) } else { log_brush(ctx, memory, style, color, hatch).map(|(_, _, brush)| brush) };
            ok(brush.map_or(0, |brush| ctx.shared.borrow_mut().gdi.insert(GdiObject::Brush(brush))))
        }
        "CreatePatternBrush" => {
            let surface = pattern_bitmap(ctx, memory, args[0]);
            let mut shared = ctx.shared.borrow_mut();
            match surface {
                Some(surface) => ok(shared.gdi.insert(GdiObject::Brush(Brush::Pattern(surface)))),
                None => {
                    // (ERROR_INVALID_HANDLE in a 64-bit program, none in a
                    // 32-bit one; ctl2261.c `brush`, #2261.)
                    if shared.x64 {
                        shared.last_error = 6;
                    }
                    ok(0)
                }
            }
        }
        "CreateDIBPatternBrushPt" => {
            let Some(surface) = packed_dib_surface(memory, arg(0), args[1]) else {
                return ok(0);
            };
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Brush(Brush::Pattern(surface)));
            ok(handle)
        }
        "CreateFontIndirectA" => match read_logfont(memory, arg(0)) {
            Some(font) => {
                let styles = memory.read_bytes_at(arg(0) + 20, 3).and_then(|b| <[u8; 3]>::try_from(b).ok());
                let mut shared = ctx.shared.borrow_mut();
                let handle = shared.gdi.insert(GdiObject::Font(font));
                shared.gdi.font_styles.extend(styles.map(|s| (handle, s)));
                ok(handle)
            }
            None => ok(0),
        },
        "CreateFontA" => {
            let face = read_cstr_at(memory, arg(13));
            let font = LogFont {
                height: a(0),
                width: a(1),
                escapement: a(2),
                weight: a(4),
                italic: args[5] != 0,
                underline: args[6] != 0,
                strike: args[7] != 0,
                charset: args[8] as u8,
                pitch: args[12] as u8,
                quality: args[11] as u8,
                orientation: a(3),
                out_precision: args[9] as u8,
                clip_precision: args[10] as u8,
                face,
            };
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.gdi.insert(GdiObject::Font(font));
            shared.gdi.font_styles.insert(handle, [args[5] as u8, args[6] as u8, args[7] as u8]);
            ok(handle)
        }
        "CreateBitmap" => {
            let (width, height, bpp) = (a(0).max(0), a(1).max(0), args[3] as u16);
            let mono = bpp <= 1 && args[2] <= 1;
            // A 32-bit bitmap keeps each pixel's alpha byte, as on
            // Windows (#265); the other colour depths are 24-bit surfaces.
            // A size too large to make: NULL, ERROR_NOT_ENOUGH_MEMORY, as
            // Windows (no block of gigabytes asked of OTW's heap, #348).
            let made = match bpp {
                _ if mono => Surface::try_new(width, height, 1),
                32 => Surface::try_with_alpha(width, height),
                _ => Surface::try_new(width, height, 24),
            };
            let Some(mut surface) = made else {
                ctx.shared.borrow_mut().last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
                return ok(0);
            };
            if arg(4) != 0 {
                let bits_per_pixel = if mono { 1 } else { bpp.max(1) };
                let stride = ((width as usize * bits_per_pixel as usize + 15) / 16) * 2;
                if let Some(bytes) = memory.read_bytes_at(arg(4), stride * height as usize) {
                    for y in 0..height as usize {
                        for x in 0..width as usize {
                            let row = &bytes[y * stride..];
                            let color = match bits_per_pixel {
                                1 => {
                                    if row[x / 8] & (0x80 >> (x % 8)) != 0 {
                                        0xFFFFFF
                                    } else {
                                        0
                                    }
                                }
                                8 => {
                                    let palette = halftone_palette();
                                    palette[row[x] as usize]
                                }
                                16 => {
                                    let v = u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]) as u32;
                                    expand(v, 0x7C00) << 16
                                        | expand(v, 0x03E0) << 8
                                        | expand(v, 0x1F)
                                }
                                24 => {
                                    (row[x * 3 + 2] as u32) << 16
                                        | (row[x * 3 + 1] as u32) << 8
                                        | row[x * 3] as u32
                                }
                                32 => u32::from_le_bytes([row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]]),
                                _ => 0,
                            };
                            surface.put(x as i32, y as i32, color);
                        }
                    }
                }
            }
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Bitmap(Bitmap { surface, dib: None }));
            ok(handle)
        }
        "CreateCompatibleBitmap" => {
            let mut shared = ctx.shared.borrow_mut();
            // The display's format: 32 bits a pixel whose alpha byte GDI
            // keeps, as on Windows (#268); monochrome for a DC with a
            // monochrome bitmap in it.
            let bpp = if shared.gdi.dc_bpp(args[0]) == 1 { 1 } else { 32 };
            // Too large to make: NULL, ERROR_NOT_ENOUGH_MEMORY (#348).
            let made = if bpp == 1 {
                Surface::try_new(a(1).max(0), a(2).max(0), 1)
            } else {
                Surface::try_with_alpha(a(1).max(0), a(2).max(0))
            };
            let Some(mut surface) = made else {
                drop(shared);
                ctx.shared.borrow_mut().last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
                return ok(0);
            };
            if bpp != 1 {
                surface.pixels.fill(0);
            }
            let handle = shared
                .gdi
                .insert(GdiObject::Bitmap(Bitmap { surface, dib: None }));
            ok(handle)
        }
        "CreateDIBitmap" => {
            let palette = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.palette_of(&attrs)
            };
            let Some(header) = read_dib_info(memory, arg(1), 0, &palette) else {
                return ok(0);
            };
            // As CreateCompatibleBitmap: the display's 32 bits with alpha
            // (#268), or monochrome.
            let (width, height) = (header.width.abs(), header.height.abs());
            let mut surface = if args[0] != 0 && ctx.shared.borrow().gdi.dc_bpp(args[0]) == 1 {
                Surface::new(width, height, 1)
            } else {
                Surface::with_alpha(width, height)
            };
            if args[2] & 4 != 0 && arg(3) != 0 {
                if let Some(info) = read_dib_info(memory, arg(4), args[5], &palette) {
                    let size = if info.compression == 1 || info.compression == 2 {
                        info.size_image as usize
                    } else {
                        info.image_size()
                    };
                    let bits = memory.read_bytes_at(arg(3), size).unwrap_or_default();
                    decode_dib(
                        &info,
                        &bits,
                        &mut surface,
                        0,
                        info.height.unsigned_abs() as usize,
                    );
                }
            }
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Bitmap(Bitmap { surface, dib: None }));
            ok(handle)
        }
        "CreateDIBSection" => {
            let palette = default_palette();
            let Some(mut info) = read_dib_info(memory, arg(1), args[2], &palette) else {
                return ok(0);
            };
            // BI_BITFIELDS: no DIB_PAL_COLORS, no mask of 0 (any other
            // mask goes); a 16-bit BI_RGB section is a 5-5-5 BI_BITFIELDS
            // one, as GetObject shows (Wine's tests, #269).
            match info.masks {
                Some(_) if args[2] != 0 => return ok(0),
                Some((r, g, b)) if r == 0 || g == 0 || b == 0 => return ok(0),
                None if info.bpp == 16 => info.masks = Some(MASKS_555),
                _ => {}
            }
            let size = info.image_size() as u32;
            // On a file mapping (hSection): the bits are in a view of it,
            // what is there already (#1367).
            let mut view = None;
            let bits = if args[4] != 0 {
                match dib_view::map(ctx, memory, args[4], args[5], size) {
                    Ok((base, bits)) => {
                        view = Some(DibView { section: args[4], offset: args[5], view: base, deleted: false });
                        bits
                    }
                    Err(error) => {
                        if let Some(error) = error {
                            ctx.shared.borrow_mut().last_error = error;
                        }
                        return ok(0);
                    }
                }
            } else {
                // (A 64-bit process's heap grows when full, as for
                // HeapAlloc: VLC's Qt calls qFatal when this fails.)
                let bits = crate::win32::vmem::heap_alloc(ctx, memory, size.max(4)).unwrap_or(0);
                if bits == 0 {
                    return ok(0);
                }
                let _ = memory.write_bytes(bits, &vec![0u8; size as usize]);
                bits
            };
            if arg(3) != 0 {
                let _ = memory.write_ptr_at(arg(3), bits as u64);
            }
            let colors = if info.bpp <= 8 {
                info.colors.clone()
            } else {
                Vec::new()
            };
            let mut surface = Surface::new(
                info.width.abs(),
                info.height.abs(),
                if info.bpp == 1 && colors.first() == Some(&0) && colors.get(1) == Some(&0xFFFFFF) {
                    1
                } else {
                    24
                },
            );
            let zero = colors.first().copied().unwrap_or(0);
            surface.pixels.fill(zero);
            let section = DibSection {
                bits,
                bpp: info.bpp,
                width: info.width,
                height: info.height,
                colors,
                masks: info.masks,
            };
            // A 32-bit section's pixels keep their alpha byte through
            // drawing, as on Windows (#264).
            surface.alpha = has_alpha_byte(&section);
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Bitmap(Bitmap {
                    surface,
                    dib: Some(section),
                }));
            if let Some(view) = view {
                let mut shared = ctx.shared.borrow_mut();
                shared.gdi.dib_views.insert(handle, view);
                // (The picture is what the mapping holds.)
                sync_in(memory, &mut shared, handle);
            }
            ok(handle)
        }
        "CreateRectRgn" => {
            let region = Region::from_rect(Rect::new(a(0), a(1), a(2), a(3)).normalized());
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Region(region));
            ok(handle)
        }
        "CreateRectRgnIndirect" => {
            let rect = read_rect_at(memory, arg(0)).unwrap_or_default().normalized();
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Region(Region::from_rect(rect)));
            ok(handle)
        }
        // Windows' elliptic and round-rect regions (see Region::round_rect):
        // an ellipse is a round rectangle with corners its whole size.
        "CreateEllipticRgn" | "CreateEllipticRgnIndirect" | "CreateRoundRectRgn" => {
            let rect = if name == "CreateEllipticRgnIndirect" {
                read_rect_at(memory, arg(0)).unwrap_or_default()
            } else {
                Rect::new(a(0), a(1), a(2), a(3))
            };
            let (ew, eh) = if name == "CreateRoundRectRgn" { (a(4), a(5)) } else { (rect.right - rect.left, rect.bottom - rect.top) };
            let region = Region::round_rect(rect.left, rect.top, rect.right, rect.bottom, ew, eh);
            let handle = ctx.shared.borrow_mut().gdi.insert(GdiObject::Region(region));
            ok(handle)
        }
        "CreatePolygonRgn" => {
            let points = read_points(memory, arg(0), args[1]);
            // (Coordinates GDI makes no region of: NULL, #2261.)
            let Some(points) = super::more::region_points(&points) else { return ok(0) };
            let spans = gfx::polygon_spans(&points, args[2] == 2);
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Region(Region::from_spans(&spans)));
            ok(handle)
        }
        "SetRectRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(GdiObject::Region(region)) = shared.gdi.objects.get_mut(&args[0]) {
                *region = Region::from_rect(Rect::new(a(1), a(2), a(3), a(4)).normalized());
                return ok(1);
            }
            ok(0)
        }
        "CombineRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            let get = |handle: u32, shared: &SharedState| match shared.gdi.objects.get(&handle) {
                Some(GdiObject::Region(region)) => Some(region.clone()),
                _ => None,
            };
            let Some(src1) = get(args[1], &shared) else {
                return ok(0);
            };
            let src2 = get(args[2], &shared).unwrap_or_default();
            let result = match args[3] {
                1 => src1.intersect(&src2),
                2 => src1.union(&src2),
                3 => src1.xor(&src2),
                4 => src1.subtract(&src2),
                _ => src1,
            };
            let kind = region_kind(&result);
            if let Some(GdiObject::Region(region)) = shared.gdi.objects.get_mut(&args[0]) {
                *region = result;
                return ok(kind);
            }
            ok(0)
        }
        "OffsetRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(GdiObject::Region(region)) = shared.gdi.objects.get_mut(&args[0]) {
                region.offset(a(1), a(2));
                let kind = region_kind(region);
                return ok(kind);
            }
            ok(0)
        }
        "GetRgnBox" => {
            let region = match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Region(region)) => region.clone(),
                _ => return ok(0),
            };
            let _ = write_rect_at(memory, arg(1), region.bounds());
            ok(region_kind(&region))
        }
        // GetRegionData(region, size, RGNDATA*): the RGNDATAHEADER (dwSize
        // 32, iType RDH_RECTANGLES, nCount, nRgnSize, rcBound) and the
        // rectangles after it, y-x banded (Region::banded). With no buffer
        // the size it needs; with one too small 0; else `size`.
        "GetRegionData" => {
            let Some(rects) = (match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Region(region)) => Some(region.banded()),
                _ => None,
            }) else {
                return ok(0);
            };
            let needed = 32 + 16 * rects.len() as u32;
            if arg(2) == 0 {
                return ok(needed);
            }
            if args[1] < needed {
                return ok(0);
            }
            let bound = rects.iter().fold(Rect::default(), |acc, r| acc.union(r));
            let mut data = Vec::with_capacity(needed as usize);
            for value in [32, 1, rects.len() as u32, 16 * rects.len() as u32] {
                data.extend_from_slice(&value.to_le_bytes());
            }
            for rect in std::iter::once(&bound).chain(&rects) {
                for value in [rect.left, rect.top, rect.right, rect.bottom] {
                    data.extend_from_slice(&value.to_le_bytes());
                }
            }
            ok(if memory.write_bytes_at(arg(2), &data).is_some() { args[1] } else { 0 })
        }
        // ExtCreateRegion(XFORM*, size, RGNDATA*): a region of the
        // rectangles (nCount of them after the 32-byte header), each moved
        // through the XFORM when one is given.
        "ExtCreateRegion" => match ext_create_region(memory, arg(0), args[1], arg(2)) {
            Some(region) => ok(ctx.shared.borrow_mut().gdi.insert(GdiObject::Region(region))),
            None => ok(0),
        },
        // Mirrored DCs (#805, `mirror`): the old layout, GDI_ERROR for no
        // DC.
        "SetLayout" => ok(mirror::set_layout(&mut ctx.shared.borrow_mut(), args[0], args[1])),
        "GetLayout" => ok(mirror::get_layout(&ctx.shared.borrow(), args[0])),
        // GdiEntry13, DdQueryDisplaySettingsUniqueness: a count that
        // changes with the display mode. WPF's composition engine looks
        // it up by name and calls it without checking (#58).
        "GdiEntry13" => ok(1),
        // RectInRegion(region, RECT*): whether any of the rectangle is in
        // the region (WPF's dirty regions).
        "RectInRegion" => {
            let rect = read_rect_at(memory, arg(1)).unwrap_or_default();
            let inside = match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Region(region)) => region.intersects_rect(&rect),
                _ => false,
            };
            ok(inside as u32)
        }
        "PtInRegion" => {
            let inside = match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Region(region)) => region.contains(a(1), a(2)),
                _ => false,
            };
            ok(inside as u32)
        }
        "CreatePalette" => {
            // (The LOGPALETTE whole, #2028.)
            let count = memory.read_u16_at(arg(0) + 2).unwrap_or(0) as usize;
            let bytes = memory
                .read_bytes_at(arg(0) + 4, count * 4)
                .unwrap_or_default();
            let entries = bytes
                .chunks_exact(4)
                .map(|c| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32)
                .collect();
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Palette(entries));
            ok(handle)
        }
        "CreateHalftonePalette" => {
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Palette(halftone_palette()));
            ok(handle)
        }
        "GetPaletteEntries" => {
            let entries = match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Palette(entries)) => entries.clone(),
                _ => return ok(0),
            };
            if arg(3) == 0 {
                return ok(entries.len() as u32);
            }
            let start = args[1] as usize;
            let end = (start + args[2] as usize).min(entries.len());
            let mut bytes = Vec::new();
            for entry in entries.iter().take(end).skip(start) {
                bytes.extend_from_slice(&[
                    (entry >> 16) as u8,
                    (entry >> 8) as u8,
                    *entry as u8,
                    0,
                ]);
            }
            let _ = memory.write_bytes_at(arg(3), &bytes);
            ok(end.saturating_sub(start) as u32)
        }
        "SetPaletteEntries" => {
            let bytes = memory
                .read_bytes_at(arg(3), args[2] as usize * 4)
                .unwrap_or_default();
            let mut shared = ctx.shared.borrow_mut();
            if let Some(GdiObject::Palette(entries)) = shared.gdi.objects.get_mut(&args[0]) {
                for (index, chunk) in bytes.chunks_exact(4).enumerate() {
                    let slot = args[1] as usize + index;
                    if slot < entries.len() {
                        entries[slot] =
                            (chunk[0] as u32) << 16 | (chunk[1] as u32) << 8 | chunk[2] as u32;
                    }
                }
                return ok(args[2]);
            }
            ok(0)
        }
        "ResizePalette" => {
            let mut shared = ctx.shared.borrow_mut();
            // (A LOGPALETTE has a WORD of entries: no more, #350.)
            if args[1] > 0xFFFF {
                return ok(0);
            }
            if let Some(GdiObject::Palette(entries)) = shared.gdi.objects.get_mut(&args[0]) {
                entries.resize(args[1] as usize, 0);
                return ok(1);
            }
            ok(0)
        }
        "GetNearestPaletteIndex" => {
            let entries = match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Palette(entries)) => entries.clone(),
                _ => return ok(u32::MAX),
            };
            if entries.is_empty() {
                return ok(u32::MAX);
            }
            ok(nearest_index(&entries, colorref_to_rgb(args[1] & 0xFF_FFFF)) as u32)
        }
        "GetNearestColor" => {
            let shared = ctx.shared.borrow();
            let attrs = shared
                .gdi
                .dcs
                .get(&args[0])
                .map(|dc| dc.attrs.clone())
                .unwrap_or_default();
            let rgb = shared.gdi.color(&attrs, args[1]);
            let rgb = if shared.gdi.dc_bpp(args[0]) == 1 {
                if rgb == 0xFFFFFF {
                    rgb
                } else {
                    0
                }
            } else {
                rgb
            };
            ok(rgb_to_colorref(rgb))
        }
        "SelectPalette" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.gdi.dcs.get_mut(&args[0]) {
                Some(dc) => {
                    let previous = dc.attrs.palette;
                    dc.attrs.palette = args[1];
                    ok(previous)
                }
                None => ok(0),
            }
        }
        "RealizePalette" => ok(0),
        "UnrealizeObject" => ok(1),
        "DeleteObject" => {
            let handle = args[0];
            if GdiState::is_stock(handle) {
                return ok(1);
            }
            let mut guard = ctx.shared.borrow_mut();
            let shared = &mut *guard;
            let Some(object) = shared.gdi.objects.remove(&handle) else { return ok(0) };
            shared.gdi.font_styles.remove(&handle);
            // A DIB section's bits go back to the heap, unless a DC still
            // has it selected (its program may draw there yet). They were
            // never given back: each backing store Qt made and deleted as
            // VLC looped a clip stayed, until CreateDIBSection failed.
            // A selected one's go back once it is deselected or its DC
            // deleted (#1365).
            if let GdiObject::Bitmap(Bitmap { dib: Some(section), .. }) = &object {
                // One on a file mapping: its view goes, now or once no
                // DC holds it (`dib_view::release`, #1367); mapped bits
                // never go to the heap.
                if let Some(view) = shared.gdi.dib_views.get_mut(&handle) {
                    view.deleted = true;
                } else {
                    shared.gdi.orphan_bits.push((handle, section.bits));
                    shared.gdi.free_orphan_bits(&shared.heap);
                }
            }
            drop(guard);
            dib_view::release(ctx, memory);
            ok(1)
        }
        "SelectObject" => {
            let (hdc, handle) = (args[0], args[1]);
            let mut guard = ctx.shared.borrow_mut();
            let shared = &mut *guard;
            let kind = match shared.gdi.objects.get(&handle) {
                Some(GdiObject::Pen(_)) => 1,
                Some(GdiObject::Brush(_)) => 2,
                Some(GdiObject::Font(_)) => 6,
                Some(GdiObject::Bitmap(_)) => 7,
                Some(GdiObject::Region(region)) => {
                    let region = region.clone();
                    mirror::refresh(shared, hdc);
                    if let Some(dc) = shared.gdi.dcs.get_mut(&hdc) {
                        let region = dc.attrs.mirror_region(&region);
                        let kind = region_kind(&region);
                        dc.attrs.clip = Some(region);
                        return ok(kind);
                    }
                    return ok(0);
                }
                _ => return ok(0),
            };
            let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else {
                return ok(0);
            };
            let previous = match kind {
                1 => std::mem::replace(&mut dc.attrs.pen, handle),
                2 => std::mem::replace(&mut dc.attrs.brush, handle),
                6 => std::mem::replace(&mut dc.attrs.font, handle),
                _ => {
                    if !matches!(dc.target, DcTarget::Memory) {
                        return ok(0);
                    }
                    let previous = std::mem::replace(&mut dc.attrs.bitmap, handle);
                    dc.attrs.clip = None;
                    previous
                }
            };
            if kind == 7 {
                // (A mirrored DC mirrors in its new bitmap's width.)
                mirror::refresh(shared, hdc);
                // A deleted section deselected: its bits go (#1365), or
                // its view of a file mapping (#1367).
                shared.gdi.free_orphan_bits(&shared.heap);
                drop(guard);
                dib_view::release(ctx, memory);
            }
            ok(previous)
        }
        "GetCurrentObject" => {
            let shared = ctx.shared.borrow();
            let Some(dc) = shared.gdi.dcs.get(&args[0]) else {
                return ok(0);
            };
            ok(match args[1] {
                1 => dc.attrs.pen,
                2 => dc.attrs.brush,
                5 => dc.attrs.palette,
                6 => dc.attrs.font,
                7 => dc.attrs.bitmap,
                _ => 0,
            })
        }
        "GetObjectType" => {
            let kind = object_type(&ctx.shared.borrow(), args[0]);
            ok(kind)
        }
        "GetObjectA" => {
            // (The buffer whole, #2028.)
            let (handle, size, out) = (args[0], args[1] as usize, arg(2));
            let object = ctx.shared.borrow().gdi.objects.get(&handle).cloned();
            let bytes: Vec<u8> = match object {
                Some(GdiObject::Pen(pen)) => {
                    let x64 = memory.ptr_size() == 8;
                    if out == 0 {
                        // The size: what a big enough buffer gets.
                        return ok(pen_object_bytes(&pen, usize::MAX, x64).map_or(0, |b| b.len()) as u32);
                    }
                    let Some(bytes) = pen_object_bytes(&pen, size, x64) else { return ok(0) };
                    let _ = memory.write_bytes_at(out, &bytes);
                    return ok(bytes.len() as u32);
                }
                Some(GdiObject::Brush(brush)) => {
                    let (style, color, hatch) = match brush {
                        Brush::Null => (1, 0, 0),
                        Brush::Solid(color) => (0, color, 0),
                        Brush::Hatch(style, color) => (2, color, style),
                        Brush::Pattern(_) => (3, 0, 0),
                    };
                    let mut b = Vec::new();
                    for v in [style, color, hatch] {
                        b.extend_from_slice(&v.to_le_bytes());
                    }
                    // LOGBRUSH's lbHatch is a ULONG_PTR: 16 bytes in a
                    // 64-bit program, and a brush answers its whole size
                    // whatever the buffer's (gui2261.c "objects", #2261;
                    // no size at all: 0 there, the whole in a 32-bit one).
                    let x64 = memory.ptr_size() == 8;
                    if x64 {
                        b.extend_from_slice(&[0; 4]);
                    }
                    if out == 0 {
                        return ok(b.len() as u32);
                    }
                    if size == 0 {
                        return ok(if x64 { 0 } else { b.len() as u32 });
                    }
                    let _ = memory.write_bytes_at(out, &b[..b.len().min(size)]);
                    return ok(b.len() as u32);
                }
                Some(GdiObject::Font(font)) => {
                    let mut b = logfont_bytes(&font);
                    if let Some(given) = ctx.shared.borrow().gdi.font_styles.get(&handle) {
                        b[20..23].copy_from_slice(given);
                    }
                    b
                }
                Some(GdiObject::Bitmap(bitmap)) => {
                    let surface = &bitmap.surface;
                    let bpp = match &bitmap.dib {
                        Some(section) => section.bpp,
                        None => ddb_bpp(surface),
                    };
                    let width_bytes = match &bitmap.dib {
                        Some(_) => ((surface.width as u32 * bpp as u32 + 31) / 32) * 4,
                        None => ((surface.width as u32 * bpp as u32 + 15) / 16) * 2,
                    };
                    let mut b = Vec::new();
                    for v in [
                        0u32,
                        surface.width as u32,
                        surface.height as u32,
                        width_bytes,
                    ] {
                        b.extend_from_slice(&v.to_le_bytes());
                    }
                    b.extend_from_slice(&1u16.to_le_bytes());
                    b.extend_from_slice(&bpp.to_le_bytes());
                    let bits = bitmap.dib.as_ref().map_or(0, |d| d.bits);
                    // In a 64-bit process bmBits is 8 bytes, aligned: at
                    // offset 24 (BITMAP is 32); DIBSECTION's dshSection is
                    // too (104 in all).
                    let x64 = memory.ptr_size() == 8;
                    if x64 {
                        b.extend_from_slice(&[0; 4]);
                        b.extend_from_slice(&(bits as u64).to_le_bytes());
                    } else {
                        b.extend_from_slice(&bits.to_le_bytes());
                    }
                    if let Some(section) = &bitmap.dib {
                        if size >= if x64 { 104 } else { 84 } {
                            // DIBSECTION: BITMAP + BITMAPINFOHEADER + masks + section.
                            for v in [40u32, section.width as u32, section.height as u32] {
                                b.extend_from_slice(&v.to_le_bytes());
                            }
                            b.extend_from_slice(&1u16.to_le_bytes());
                            b.extend_from_slice(&section.bpp.to_le_bytes());
                            let image = ((section.width.unsigned_abs() * section.bpp as u32 + 31)
                                / 32)
                                * 4
                                * section.height.unsigned_abs();
                            for v in [
                                if section.masks.is_some() { 3u32 } else { 0 },
                                image,
                                0,
                                0,
                                section.colors.len() as u32,
                                0,
                            ] {
                                b.extend_from_slice(&v.to_le_bytes());
                            }
                            let (r, g, bl) = section.masks.unwrap_or((0, 0, 0));
                            for v in [r, g, bl] {
                                b.extend_from_slice(&v.to_le_bytes());
                            }
                            // dshSection (pointer-sized, aligned), dsOffset:
                            // CreateDIBSection's hSection and dwOffset (#1367).
                            let view = ctx.shared.borrow().gdi.dib_views.get(&handle).copied();
                            let (section, offset) = view.map_or((0, 0), |v| (v.section, v.offset));
                            if x64 {
                                b.extend_from_slice(&[0; 4]);
                                b.extend_from_slice(&u64::from(section).to_le_bytes());
                                b.extend_from_slice(&offset.to_le_bytes());
                                b.extend_from_slice(&[0; 4]);
                            } else {
                                b.extend_from_slice(&section.to_le_bytes());
                                b.extend_from_slice(&offset.to_le_bytes());
                            }
                        }
                    }
                    b
                }
                Some(GdiObject::Palette(entries)) => (entries.len() as u16).to_le_bytes().to_vec(),
                _ => return ok(0),
            };
            if out == 0 {
                return ok(bytes.len() as u32);
            }
            // A pen, bitmap or palette in a buffer too short for it:
            // nothing (gui2261.c "objects", #2261). A font is cut to the
            // buffer.
            let whole = match object_type(&ctx.shared.borrow(), handle) {
                1 => 16,
                7 => if memory.ptr_size() == 8 { 32 } else { 24 },
                5 => 2,
                _ => 0,
            };
            if size < whole {
                return ok(0);
            }
            let length = bytes.len().min(size);
            let _ = memory.write_bytes_at(out, &bytes[..length]);
            ok(length as u32)
        }

        // ── DC attributes ──
        "SetBkColor"
        | "SetTextColor"
        | "SetBkMode"
        | "SetROP2"
        | "SetPolyFillMode"
        | "SetStretchBltMode"
        | "SetTextAlign"
        | "SetMapMode"
        | "SetTextCharacterExtra"
        | "SetArcDirection" => {
            let mut shared = ctx.shared.borrow_mut();
            let screen = shared.gui.screen;
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(if name == "SetBkColor" || name == "SetTextColor" {
                    u32::MAX
                } else {
                    0
                });
            };
            let value = args[1];
            let slot = match name {
                "SetBkColor" => &mut dc.attrs.bk_color,
                "SetTextColor" => &mut dc.attrs.text_color,
                "SetBkMode" => &mut dc.attrs.bk_mode,
                "SetROP2" => &mut dc.attrs.rop2,
                "SetPolyFillMode" => &mut dc.attrs.poly_fill,
                "SetStretchBltMode" => &mut dc.attrs.stretch_mode,
                "SetTextAlign" => &mut dc.attrs.text_align,
                "SetArcDirection" => &mut dc.attrs.arc_direction,
                "SetTextCharacterExtra" => {
                    let previous = dc.attrs.char_extra;
                    dc.attrs.char_extra = value as i32;
                    return ok(previous as u32);
                }
                _ => {
                    // (The mode the DC is in: nothing changes, #1454.)
                    let previous = dc.attrs.map_mode;
                    if value == previous {
                        return ok(previous);
                    }
                    dc.attrs.map_mode = value;
                    // Metric modes (and MM_ISOTROPIC: MM_LOMETRIC's) from
                    // the screen's size in micrometres, y upwards (#1454).
                    match (value, mapping::metric_extents(if value == 7 { 2 } else { value }, screen)) {
                        (1, _) => {
                            dc.attrs.window_ext = (1, 1);
                            dc.attrs.viewport_ext = (1, 1);
                        }
                        (2..=7, Some((window, viewport))) => {
                            dc.attrs.window_ext = window;
                            dc.attrs.viewport_ext = viewport;
                        }
                        _ => {}
                    }
                    return ok(previous);
                }
            };
            let previous = std::mem::replace(slot, value);
            ok(previous)
        }
        "GetBkColor" | "GetTextColor" | "GetBkMode" | "GetROP2" | "GetPolyFillMode" | "GetArcDirection"
        | "GetStretchBltMode" | "GetTextAlign" | "GetMapMode" => {
            let shared = ctx.shared.borrow();
            let Some(dc) = shared.gdi.dcs.get(&args[0]) else {
                return ok(0);
            };
            ok(match name {
                "GetBkColor" => dc.attrs.bk_color,
                "GetTextColor" => dc.attrs.text_color,
                "GetBkMode" => dc.attrs.bk_mode,
                "GetROP2" => dc.attrs.rop2,
                "GetPolyFillMode" => dc.attrs.poly_fill,
                "GetArcDirection" => dc.attrs.arc_direction,
                "GetStretchBltMode" => dc.attrs.stretch_mode,
                "GetTextAlign" => dc.attrs.text_align,
                // (MM_ANISOTROPIC for a mirrored MM_TEXT DC.)
                _ => dc.attrs.reported_map_mode(),
            })
        }
        // The colours DC_BRUSH and DC_PEN draw in (#303): the old one
        // back, CLR_INVALID for no DC.
        "SetDCBrushColor" | "SetDCPenColor" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else { return ok(u32::MAX) };
            let slot = if name == "SetDCBrushColor" { &mut dc.attrs.dc_brush_color } else { &mut dc.attrs.dc_pen_color };
            ok(std::mem::replace(slot, args[1]))
        }
        "GetDCBrushColor" | "GetDCPenColor" => {
            let shared = ctx.shared.borrow();
            let Some(dc) = shared.gdi.dcs.get(&args[0]) else { return ok(u32::MAX) };
            ok(if name == "GetDCBrushColor" { dc.attrs.dc_brush_color } else { dc.attrs.dc_pen_color })
        }
        // SetMiterLimit(hdc, FLOAT limit, PFLOAT old): the float comes in
        // XMM1 on x64 and S0 on ARM64, where the pointer moves up a
        // register.
        "SetMiterLimit" => {
            let (limit, old) = miter_args(memory, args);
            let limit = f32::from_bits(limit);
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else { return ok(0) };
            let previous = std::mem::replace(&mut dc.attrs.miter_limit, limit);
            drop(shared);
            if old != 0 {
                let _ = memory.write_u32(old, previous.to_bits());
            }
            ok(1)
        }
        "GetMiterLimit" => {
            let limit = ctx.shared.borrow().gdi.dcs.get(&args[0]).map(|dc| dc.attrs.miter_limit);
            let Some(limit) = limit else { return ok(0) };
            if arg(1) != 0 {
                let _ = memory.write_u32_at(arg(1), limit.to_bits());
            }
            ok(1)
        }
        "SetMapperFlags" => ok(0),
        "SetColorAdjustment" => ok(1),
        "SetTextJustification" => ok(1),
        "SetBrushOrgEx"
        | "SetWindowOrgEx"
        | "SetViewportOrgEx"
        | "SetWindowExtEx"
        | "SetViewportExtEx"
        | "OffsetWindowOrgEx"
        | "OffsetViewportOrgEx" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(0);
            };
            let fixed_ext = matches!(name, "SetWindowExtEx" | "SetViewportExtEx")
                && !matches!(dc.attrs.map_mode, 7 | 8);
            let slot = match name {
                "SetBrushOrgEx" => &mut dc.attrs.brush_org,
                "SetWindowOrgEx" | "OffsetWindowOrgEx" => &mut dc.attrs.window_org,
                "SetViewportOrgEx" | "OffsetViewportOrgEx" => &mut dc.attrs.viewport_org,
                "SetWindowExtEx" => &mut dc.attrs.window_ext,
                _ => &mut dc.attrs.viewport_ext,
            };
            let previous = *slot;
            if !fixed_ext {
                if name.starts_with("Offset") {
                    *slot = (slot.0 + a(1), slot.1 + a(2));
                } else if !(name.ends_with("ExtEx") && (a(1) == 0 || a(2) == 0)) {
                    *slot = (a(1), a(2));
                }
            }
            if name.ends_with("ExtEx") {
                dc.attrs.fix_isotropic();
            }
            drop(shared);
            write_point(memory, arg(3), previous);
            ok(1)
        }
        "ScaleWindowExtEx" | "ScaleViewportExtEx" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(0);
            };
            let slot = if name == "ScaleWindowExtEx" {
                &mut dc.attrs.window_ext
            } else {
                &mut dc.attrs.viewport_ext
            };
            let previous = *slot;
            if matches!(dc.attrs.map_mode, 7 | 8) && a(2) != 0 && a(4) != 0 {
                *slot = (slot.0 * a(1) / a(2), slot.1 * a(3) / a(4));
                dc.attrs.fix_isotropic();
            }
            drop(shared);
            write_point(memory, arg(5), previous);
            ok(1)
        }
        "GetWindowOrgEx"
        | "GetViewportOrgEx"
        | "GetWindowExtEx"
        | "GetViewportExtEx"
        | "GetCurrentPositionEx" => {
            let value = {
                let shared = ctx.shared.borrow();
                let Some(dc) = shared.gdi.dcs.get(&args[0]) else {
                    return ok(0);
                };
                match name {
                    "GetWindowOrgEx" => dc.attrs.window_org,
                    "GetViewportOrgEx" => dc.attrs.viewport_org,
                    "GetWindowExtEx" => dc.attrs.window_ext,
                    "GetViewportExtEx" => dc.attrs.viewport_ext,
                    _ => dc.attrs.pos,
                }
            };
            write_point(memory, arg(1), value);
            ok(1)
        }
        "GetDCOrgEx" => {
            let origin = {
                let shared = ctx.shared.borrow();
                resolve(&shared, args[0])
                    .map(|resolved| {
                        let (ox, oy) = resolved.origin;
                        match resolved.key {
                            SurfaceKey::Window(top) => shared
                                .gui
                                .window(top)
                                .map(|w| (w.x + ox, w.y + oy))
                                .unwrap_or((ox, oy)),
                            _ => (ox, oy),
                        }
                    })
                    .unwrap_or((0, 0))
            };
            write_point(memory, arg(1), origin);
            ok(1)
        }
        "LPtoDP" | "DPtoLP" => {
            mirror::refresh(&mut ctx.shared.borrow_mut(), args[0]);
            let attrs = ctx
                .shared
                .borrow()
                .gdi
                .dcs
                .get(&args[0])
                .map(|dc| dc.attrs.clone());
            let Some(attrs) = attrs else {
                return ok(0);
            };
            let points = read_points(memory, arg(1), args[2]);
            // (A 32-bit program's gdi32 cuts LPtoDP's sixteenths down, #1454.)
            let wide = crate::win32::ptr_size(ctx) == 8;
            for (index, (x, y)) in points.into_iter().enumerate() {
                let point = if name == "LPtoDP" {
                    attrs.lp_to_dp_api(x, y, wide)
                } else {
                    attrs.dp_to_lp_api(x, y)
                };
                write_point(memory, arg(1) + index as u64 * 8, point);
            }
            ok(1)
        }
        "GetDeviceCaps" => {
            // The printer's page and resolution (#644).
            if let Some(value) = ctx.shared.borrow().gdi.printers.get(&args[0]).and_then(|page| page.caps(args[1])) {
                return ok(value as u32);
            }
            let bpp = ctx.shared.borrow().gdi.dc_bpp(args[0]);
            let (screen_w, screen_h) = ctx.shared.borrow().gui.screen;
            // The calling thread's DPI (#23): 96 unaware, else the system's.
            let dpi = crate::win32::dpi::thread_dpi(&ctx.shared.borrow(), memory.current_thread()) as i32;
            let value: i32 = match args[1] {
                0 => 0x400,                // DRIVERVERSION
                2 => 1,                    // TECHNOLOGY: DT_RASDISPLAY
                4 => screen_mm(screen_w), // HORZSIZE (mm)
                6 => screen_mm(screen_h), // VERTSIZE
                8 => screen_w,
                10 => screen_h,
                // BITSPIXEL: the display's 32 (#268), or a monochrome
                // bitmap's 1.
                12 => {
                    if bpp == 1 {
                        1
                    } else {
                        crate::win32::adapter::BITS as i32
                    }
                }
                14 => 1,      // PLANES
                16 => -1,     // NUMBRUSHES
                18 => -1,     // NUMPENS
                20 => 0,      // NUMMARKERS
                22 => 0,      // NUMFONTS
                24 => -1,     // NUMCOLORS
                26 => 0,      // PDEVICESIZE
                28 => 0xFF,   // CURVECAPS
                30 => 0xFE,   // LINECAPS
                32 => 0xFF,   // POLYGONALCAPS
                34 => 0x7807, // TEXTCAPS
                36 => 1,      // CLIPCAPS
                38 => 0x7E99, // RASTERCAPS without RC_PALETTE
                40 => 36,
                42 => 36,
                44 => 51,
                88 | 90 => dpi, // LOGPIXELSX/Y
                104 => 0,       // SIZEPALETTE
                106 => 20,      // NUMRESERVED
                108 => 24,      // COLORRES
                110..=115 => 0, // printer physical metrics
                // DESKTOPVERTRES and DESKTOPHORZRES (#1454): the physical
                // screen, also to a DPI-unaware program (#1771).
                117 => crate::win32::virtualized::host_screen(&ctx.shared.borrow().gui).1,
                118 => crate::win32::virtualized::host_screen(&ctx.shared.borrow().gui).0,
                _ => 0,
            };
            ok(value as u32)
        }

        // ── Clipping ──
        "SelectClipRgn" | "ExtSelectClipRgn" => {
            let mode = if name == "SelectClipRgn" { 5 } else { args[2] };
            let mut shared = ctx.shared.borrow_mut();
            mirror::refresh(&mut shared, args[0]);
            let region = match shared.gdi.objects.get(&args[1]) {
                Some(GdiObject::Region(region)) => Some(region.clone()),
                _ => None,
            };
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(0);
            };
            // (A mirrored DC's clip region is mirrored, as its drawing.)
            let region = region.map(|region| dc.attrs.mirror_region(&region));
            let current = dc.attrs.clip.clone();
            let next = match (mode, region) {
                (5, region) => region,
                (_, None) => current,
                (1, Some(r)) => Some(current.map(|c| c.intersect(&r)).unwrap_or(r)),
                (2, Some(r)) => current.map(|c| c.union(&r)),
                (3, Some(r)) => current.map(|c| c.xor(&r)),
                (4, Some(r)) => current.map(|c| c.subtract(&r)),
                (_, Some(r)) => Some(r),
            };
            let kind = next.as_ref().map(region_kind).unwrap_or(2);
            dc.attrs.clip = next;
            ok(kind)
        }
        "IntersectClipRect" | "ExcludeClipRect" => {
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            let resolved_bounds = resolve(shared, args[0]).map(|r| {
                let mut bounds = r.clip.clone();
                bounds.offset(-r.origin.0, -r.origin.1);
                bounds
            });
            mirror::refresh(shared, args[0]);
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(0);
            };
            let rect = dc.attrs.rect_to_dp(a(1), a(2), a(3), a(4));
            let base = dc
                .attrs
                .clip
                .clone()
                .or(resolved_bounds)
                .unwrap_or_else(|| Region::from_rect(Rect::new(-0x4000, -0x4000, 0x4000, 0x4000)));
            let next = if name == "IntersectClipRect" {
                base.intersect_rect(&rect)
            } else {
                base.subtract_rect(&rect)
            };
            let kind = region_kind(&next);
            dc.attrs.clip = Some(next);
            ok(kind)
        }
        "OffsetClipRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(0);
            };
            // (Each axis by its own scale, signed: #1035.)
            let (dx, dy) = dc.attrs.offset_to_dp(a(1), a(2));
            if let Some(clip) = &mut dc.attrs.clip {
                clip.offset(dx, dy);
                return ok(region_kind(clip));
            }
            ok(1)
        }
        "GetClipBox" => {
            mirror::refresh(&mut ctx.shared.borrow_mut(), args[0]);
            let (bounds, attrs) = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                let bounds = match resolve(&shared, args[0]) {
                    Some(resolved) => {
                        let mut clip = resolved.clip.clone();
                        clip.offset(-resolved.origin.0, -resolved.origin.1);
                        clip
                    }
                    None => Region::from_rect(Rect::new(0, 0, 1, 1)),
                };
                (bounds, attrs)
            };
            let rect = bounds.bounds();
            let _ = write_rect_at(memory, arg(1), attrs.rect_to_lp(rect));
            ok(region_kind(&bounds))
        }
        "GetClipRgn" => {
            let clip = ctx
                .shared
                .borrow()
                .gdi
                .dcs
                .get(&args[0])
                // (Not the meta region standing in for none, #2261.)
                .and_then(|dc| dc.attrs.own_clip());
            match clip {
                Some(region) => {
                    let mut shared = ctx.shared.borrow_mut();
                    if let Some(GdiObject::Region(target)) = shared.gdi.objects.get_mut(&args[1]) {
                        *target = region;
                        return ok(1);
                    }
                    ok(u32::MAX)
                }
                None => ok(0),
            }
        }
        "PtVisible" | "RectVisible" => {
            let shared = ctx.shared.borrow();
            let Some(resolved) = resolve(&shared, args[0]) else {
                return ok(0);
            };
            let visible = if name == "PtVisible" {
                let (x, y) = resolved.ctx.pt(a(1), a(2));
                resolved.clip.contains(x, y)
            } else {
                drop(shared);
                let rect = read_rect_at(memory, arg(1)).unwrap_or_default();
                let shared = ctx.shared.borrow();
                let Some(resolved) = resolve(&shared, args[0]) else {
                    return ok(0);
                };
                let device = resolved
                    .ctx
                    .rect(rect.left, rect.top, rect.right, rect.bottom);
                resolved.clip.intersects_rect(&device)
            };
            ok(visible as u32)
        }

        // ── Drawing ──
        "MoveToEx" => {
            let previous = ctx
                .shared
                .borrow()
                .gdi
                .dcs
                .get(&args[0])
                .map(|dc| dc.attrs.pos);
            let Some(previous) = previous else {
                return ok(0);
            };
            write_point(memory, arg(3), previous);
            update_pos(ctx, args[0], (a(1), a(2)));
            ok(1)
        }
        "LineTo" => {
            let (x, y) = (a(1), a(2));
            with_dc_in(ctx, memory, args[0], |dctx| dctx.lines_reach([dctx.attrs.pos, (x, y)]), |target, dctx| {
                stroke_logical_as(target, dctx, &[dctx.attrs.pos, (x, y)], false, true);
            });
            update_pos(ctx, args[0], (x, y));
            ok(1)
        }
        "PolyPolyline" => {
            // Each polyline on its own (its own caps and dashes); a count
            // under two fails the call, as Wine's test_emf_PolyPolyline
            // shows Windows does.
            let counts: Vec<u32> = memory.read_bytes_at(arg(2), args[3].min(1 << 16) as usize * 4).unwrap_or_default().chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            if counts.is_empty() || counts.iter().any(|&c| c < 2) {
                ctx.shared.borrow_mut().last_error = 87;
                return ok(0);
            }
            let total = counts.iter().fold(0u32, |a, &c| a.saturating_add(c));
            let points = read_points(memory, arg(1), total);
            with_dc_in(ctx, memory, args[0], |dctx| dctx.lines_reach(points.iter().copied()), |target, dctx| {
                let mut at = 0usize;
                for &count in &counts {
                    let end = (at + count as usize).min(points.len());
                    stroke_logical(target, dctx, &points[at.min(end)..end], false);
                    at = end;
                }
            });
            ok(1)
        }
        "Polyline" | "PolylineTo" | "PolyBezier" | "PolyBezierTo" | "PolyDraw" => {
            let points = read_points(memory, arg(1), args[2]);
            let mut last = None;
            let from_pos = name.ends_with("To") || name == "PolyDraw";
            let reach = |dctx: &DrawCtx| dctx.lines_reach(points.iter().copied().chain(from_pos.then_some(dctx.attrs.pos)));
            with_dc_in(ctx, memory, args[0], reach, |target, dctx| {
                let mut logical = Vec::new();
                if from_pos {
                    logical.push(dctx.attrs.pos);
                }
                logical.extend_from_slice(&points);
                last = logical.last().copied();
                let device: Vec<(i32, i32)> = logical.iter().map(|p| dctx.pt(p.0, p.1)).collect();
                if name.starts_with("PolyBezier") {
                    if crate::win32::gdipath::draw_wide_beziers(target, dctx, &logical) {
                        return;
                    }
                    let mut flat = Vec::new();
                    let mut index = 0;
                    if let Some(first) = device.first() {
                        flat.push(*first);
                    }
                    while index + 3 < device.len() {
                        // GDI's lines for the curve, as FlattenPath gives
                        // them (#341).
                        let curve = crate::win32::gdipath::bezier_lines([
                            device[index],
                            device[index + 1],
                            device[index + 2],
                            device[index + 3],
                        ]);
                        flat.extend(curve.into_iter().skip(1));
                        index += 3;
                    }
                    stroke_polyline(target, dctx, &flat, false);
                    if let Some(end) = flat.last() {
                        if flat.len() >= 2 && !dctx.pen.region {
                            gfx::stroke_line(target, &dctx.stroke, *end, *end, true);
                        }
                    }
                } else {
                    stroke_logical(target, dctx, &logical, false);
                }
            });
            if from_pos {
                if let Some(point) = last {
                    update_pos(ctx, args[0], point);
                }
            }
            ok(1)
        }
        "Polygon" | "PolyPolygon" => {
            // Every polygon's points, then its count of them.
            let counts: Vec<u32> = if name == "Polygon" {
                vec![args[2]]
            } else {
                memory.read_bytes_at(arg(2), args[3].min(1 << 14) as usize * 4).unwrap_or_default().chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
            };
            let total = counts.iter().fold(0u32, |a, &c| a.saturating_add(c));
            let points = read_points(memory, arg(1), total);
            with_dc_in(ctx, memory, args[0], |dctx| dctx.lines_reach(points.iter().copied()), |target, dctx| {
                // A wide pen in GM_ADVANCED: the path's points in
                // sixteenths, widened (#1232).
                if crate::win32::gdipath::draw_wide_polygons(target, dctx, &points, &counts) {
                    return;
                }
                let device: Vec<(i32, i32)> = points.iter().map(|p| dctx.pt(p.0, p.1)).collect();
                let mut polygons: Vec<&[(i32, i32)]> = Vec::new();
                let mut at = 0usize;
                for &count in &counts {
                    let end = (at + count as usize).min(device.len());
                    polygons.push(&device[at.min(end)..end]);
                    at = end;
                }
                // All of them one region (Wine's dibdrv_PolyPolygon), so
                // overlaps follow the fill mode.
                let interior = gfx::polypolygon_spans(&polygons, dctx.attrs.poly_fill == 2);
                paint_shapes(target, dctx, &polygons, true, Some(interior));
            });
            ok(1)
        }
        "Rectangle" => {
            let inset = crate::win32::gdipath::shape_inset(ctx, args[0]);
            let old_style = crate::win32::gdipath::old_style_pen(ctx, args[0]);
            with_dc_in(ctx, memory, args[0], |dctx| dctx.shape_reach([a(1), a(2), a(3), a(4)], &[]), |target, dctx| {
                if crate::win32::gdipath::draw_wide_rect(target, dctx, [a(1), a(2), a(3), a(4)], inset, old_style) {
                    return;
                }
                if dctx.stroke.is_null() && !dctx.attrs.mirrored() && (dctx.attrs.advanced || dctx.attrs.map_mode != 1) {
                    null_pen_rect(target, dctx, [a(1), a(2), a(3), a(4)]);
                    return;
                }
                if crate::win32::gdipath::turns_or_shears(&dctx.attrs) && crate::win32::gdipath::draw_thin_shape(target, dctx, name, &[a(1), a(2), a(3), a(4)]) {
                    return;
                }
                let thin = (!dctx.pen.region && !dctx.stroke.is_null()).then(|| crate::win32::gdipath::thin_rect_box(&dctx.attrs, [a(1), a(2), a(3), a(4)])).flatten();
                let mut rect = match thin {
                    Some(r) => r.offset(dctx.origin.0, dctx.origin.1),
                    None => dctx.rect(a(1), a(2), a(3), a(4)).normalized(),
                };
                // GM_ADVANCED keeps the box's right and bottom edges (a
                // played metafile's records do not); a DC back in
                // GM_COMPATIBLE does not, whatever its transform was
                // (measured, thin1197: 70 pixels for 66).
                if dctx.attrs.advanced && !dctx.attrs.compat_shapes && !dctx.stroke.is_null() {
                    rect.right += 1;
                    rect.bottom += 1;
                }
                draw_rect_shape(target, dctx, rect);
            });
            ok(1)
        }
        "Ellipse" => {
            let inset = crate::win32::gdipath::shape_inset(ctx, args[0]);
            with_dc_in(ctx, memory, args[0], |dctx| dctx.shape_reach([a(1), a(2), a(3), a(4)], &[]), |target, dctx| {
                if crate::win32::gdipath::draw_wide_shape(target, dctx, name, &[a(1), a(2), a(3), a(4)], inset) {
                    return;
                }
                if crate::win32::gdipath::draw_thin_shape(target, dctx, name, &[a(1), a(2), a(3), a(4)]) {
                    return;
                }
                let rect = dctx.rect(a(1), a(2), a(3), a(4));
                draw_ellipse(target, dctx, rect);
            });
            ok(1)
        }
        "RoundRect" => {
            let inset = crate::win32::gdipath::shape_inset(ctx, args[0]);
            with_dc_in(ctx, memory, args[0], |dctx| dctx.shape_reach([a(1), a(2), a(3), a(4)], &[]), |target, dctx| {
                if crate::win32::gdipath::draw_wide_shape(target, dctx, name, &[a(1), a(2), a(3), a(4), a(5), a(6)], inset) {
                    return;
                }
                if crate::win32::gdipath::draw_thin_shape(target, dctx, name, &[a(1), a(2), a(3), a(4), a(5), a(6)]) {
                    return;
                }
                let rect = dctx.rect(a(1), a(2), a(3), a(4));
                // The corners' size in device units (lp_to_dp of the vector).
                let (o, e) = (dctx.pt(0, 0), dctx.pt(a(5), a(6)));
                draw_round_rect(target, dctx, rect, e.0 - o.0, e.1 - o.1);
            });
            ok(1)
        }
        "Arc" | "ArcTo" | "Pie" | "Chord" | "AngleArc" => {
            // AngleArc is an ArcTo of the circle round its centre, the way
            // round its sweep says (Wine's nulldrv_AngleArc).
            let angle = (name == "AngleArc").then(|| {
                let (start, sweep) = angle_arc_floats(memory, args);
                (start, sweep, angle_arc_points((a(1), a(2)), args[3], start, sweep))
            });
            if angle.is_some() && (args[3] as i32) < 0 {
                return ok(0);
            }
            let (rect, start, end) = match angle {
                Some((_, _, (from, to))) => {
                    let (x, y, r) = (a(1), a(2), args[3] as i32);
                    ([x - r, y - r, x + r, y + r], from, to)
                }
                None => ([a(1), a(2), a(3), a(4)], (a(5), a(6)), (a(7), a(8))),
            };
            let kind = match name {
                "Arc" => ArcKind::Arc,
                "Pie" => ArcKind::Pie,
                "Chord" => ArcKind::Chord,
                _ => ArcKind::To,
            };
            let set_direction = |direction: Option<u32>| {
                let mut shared = ctx.shared.borrow_mut();
                let dc = shared.gdi.dcs.get_mut(&args[0])?;
                direction.map(|d| std::mem::replace(&mut dc.attrs.arc_direction, d))
            };
            let saved = angle.and_then(|(_, sweep, _)| set_direction(Some(if sweep >= 0.0 { 1 } else { 2 })));
            let inset = crate::win32::gdipath::shape_inset(ctx, args[0]);
            // (ArcTo's and AngleArc's line comes from the current position.)
            let reach = |dctx: &DrawCtx| dctx.shape_reach(rect, if kind == ArcKind::To { core::slice::from_ref(&dctx.attrs.pos) } else { &[] });
            with_dc_in(ctx, memory, args[0], reach, |target, dctx| {
                // A solid wide pen draws the call's path, widened (#1102).
                if angle.is_none() && crate::win32::gdipath::draw_wide_shape(target, dctx, name, &[a(1), a(2), a(3), a(4), a(5), a(6), a(7), a(8)], inset) {
                    return;
                }
                if angle.is_none() && crate::win32::gdipath::draw_thin_shape(target, dctx, name, &[a(1), a(2), a(3), a(4), a(5), a(6), a(7), a(8)]) {
                    return;
                }
                let mut r = dctx.rect(rect[0], rect[1], rect[2], rect[3]);
                // AngleArc's circle keeps its right and bottom edge, which
                // a box's ellipse leaves out: x - r to x + r both painted,
                // round its centre, and a Pie of it would close at the
                // centre itself. Windows' AngleArc path does the same
                // ((371,229) for the circle of 100 round (300,300), #324,
                // #340).
                if angle.is_some() {
                    r.right += 1;
                    r.bottom += 1;
                }
                let from = dctx.pt(dctx.attrs.pos.0, dctx.attrs.pos.1);
                draw_arc(target, dctx, r, dctx.pt(start.0, start.1), dctx.pt(end.0, end.1), kind, from);
            });
            if saved.is_some() {
                set_direction(saved);
            }
            let pos = match angle {
                Some((start, sweep, _)) => Some(angle_arc_points((a(1), a(2)), args[3], start, sweep).1),
                None if name == "ArcTo" => arc_end(rect[0], rect[1], rect[2], rect[3], end),
                None => None,
            };
            if let Some(pos) = pos {
                update_pos(ctx, args[0], pos);
            }
            ok(1)
        }
        "SetPixel" | "SetPixelV" => {
            let color = args[3];
            let pixel = |dctx: &DrawCtx| {
                let (x, y) = dctx.pt(a(1), a(2));
                Some(Reach::filling(Rect::new(x, y, x.saturating_add(1), y.saturating_add(1)), true))
            };
            let drawn = with_dc_in(ctx, memory, args[0], pixel, |target, dctx| {
                let (x, y) = dctx.pt(a(1), a(2));
                let rgb = {
                    if color >> 24 == 0 {
                        colorref_to_rgb(color)
                    } else {
                        dctx.mono.foreground
                    }
                };
                target.plot(x, y, rgb, gfx::R2_COPYPEN);
                (rgb, target.surface.get(x, y).filter(|_| target.clip.contains(x, y)))
            });
            if name == "SetPixelV" {
                return ok(1);
            }
            // (One the clip keeps from being drawn is as it was there.)
            ok(match drawn {
                Some((rgb, now)) => rgb_to_colorref(now.or_else(|| pixel_of(ctx, memory, args[0], (a(1), a(2)), false)).unwrap_or(rgb)),
                None => u32::MAX,
            })
        }
        "GetPixel" => {
            read_screen(&mut ctx.shared.borrow_mut(), args[0], (a(1), a(2), 1, 1), 0);
            ok(get_pixel(ctx, memory, args[0], a(1), a(2)).map_or(u32::MAX, rgb_to_colorref))
        }
        "ExtFloodFill" | "FloodFill" => {
            let surface_mode = name == "ExtFloodFill" && args[4] == 1;
            let color = args[3];
            with_dc(ctx, memory, args[0], |target, dctx| {
                let (x, y) = dctx.pt(a(1), a(2));
                let rgb = colorref_to_rgb(color & 0xFF_FFFF);
                let rgb = if target.surface.is_mono() {
                    if rgb == 0xFFFFFF {
                        rgb
                    } else {
                        0
                    }
                } else {
                    rgb
                };
                let spans = gfx::flood_spans(target.surface, target.clip, x, y, rgb, surface_mode);
                target.fill_spans(
                    &spans,
                    &dctx.fill,
                    gfx::R2_COPYPEN,
                    dctx.brush_origin(),
                    dctx.mono,
                );
            });
            ok(1)
        }
        // FillRgn(dc, region, brush); FrameRgn(dc, region, brush, w, h)
        // fills the region's frame, w by h wide (Region::frame);
        // PaintRgn(dc, region) fills it with the DC's brush, and
        // InvertRgn(dc, region) inverts it (as R2_NOT does).
        "FillRgn" | "FrameRgn" | "PaintRgn" | "InvertRgn" => {
            let region = match ctx.shared.borrow().gdi.objects.get(&args[1]) {
                Some(GdiObject::Region(region)) => region.clone(),
                _ => return ok(0),
            };
            let region = if name == "FrameRgn" { region.frame(a(3), a(4)) } else { region };
            let rop2 = if name == "InvertRgn" { 6 } else { gfx::R2_COPYPEN };
            let brush = match name {
                "PaintRgn" => ctx.shared.borrow().gdi.dcs.get(&args[0]).map_or(0, |dc| dc.attrs.brush),
                // (Any solid brush: R2_NOT takes no colour from it.)
                "InvertRgn" => STOCK_BASE,
                _ => args[2],
            };
            let fill = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.fill_of(&attrs, brush)
            };
            let reach = |dctx: &DrawCtx| {
                let device = |r: &Rect| dctx.rect(r.left, r.top, r.right, r.bottom);
                Some(Reach::inside(region.rects.iter().map(device).fold(Rect::default(), |all, r| all.union(&r))))
            };
            with_dc_in(ctx, memory, args[0], reach, |target, dctx| {
                for rect in &region.rects {
                    let device = dctx.rect(rect.left, rect.top, rect.right, rect.bottom);
                    target.fill_rect(
                        device,
                        &fill,
                        rop2,
                        dctx.brush_origin(),
                        dctx.mono,
                    );
                }
            });
            ok(1)
        }
        "PatBlt" => {
            let rop = (args[5] >> 16) as u8;
            let place = |dctx: &DrawCtx| {
                let (w, h) = dctx.extent(a(1), a(2), a(3), a(4));
                dctx.blit_rect(a(1), a(2), w, h).normalized()
            };
            // (BLACKNESS, PATCOPY and WHITENESS take nothing of what is there.)
            let reach = |dctx: &DrawCtx| Some(Reach::filling(place(dctx), matches!(rop, 0x00 | 0xF0 | 0xFF)));
            with_dc_in(ctx, memory, args[0], reach, |target, dctx| {
                if std::env::var_os("OTW_TRACE_GDI").is_some() {
                    eprintln!(
                        "[gdi] PatBlt {:?} rop={rop:#x} fill={:?} origin={:?}",
                        (a(1), a(2), a(3), a(4)),
                        dctx.fill,
                        dctx.origin
                    );
                }
                target.pat_blt(place(dctx), &dctx.fill, rop, dctx.brush_origin(), dctx.mono);
            });
            ok(1)
        }
        "BitBlt" | "StretchBlt" => {
            let (hdc, x, y, w, h, src_dc) = (args[0], a(1), a(2), a(3), a(4), args[5]);
            let (sx, sy, sw, sh, rop) = if name == "BitBlt" {
                (a(6), a(7), w, h, args[8])
            } else {
                (a(6), a(7), a(8), a(9), args[10])
            };
            blit_dcs(
                ctx,
                memory,
                hdc,
                (x, y, w, h),
                src_dc,
                (sx, sy, sw, sh),
                (rop >> 16) as u8,
                Select::All,
                name == "BitBlt",
            );
            ok(1)
        }
        // MaskBlt(dest, x, y, w, h, src, sx, sy, mask, mx, my, rop4):
        // the foreground ROP3 (rop4's bits 16-23) where the monochrome mask
        // is 1, the background one (bits 24-31) where it is 0; without a
        // mask a BitBlt with the foreground one.
        "MaskBlt" => {
            let (hdc, x, y, w, h, src_dc, sx, sy, mask, rop4) = (args[0], a(1), a(2), a(3), a(4), args[5], a(6), a(7), args[8], args[11]);
            let (fore, back) = ((rop4 >> 16) as u8, (rop4 >> 24) as u8);
            let select = if mask == 0 { Select::All } else { Select::Mask { bitmap: mask, x: a(9), y: a(10), background: back } };
            ok(blit_dcs(ctx, memory, hdc, (x, y, w, h), src_dc, (sx, sy, w, h), fore, select, true) as u32)
        }
        // PlgBlt(dest, POINT[3], src, sx, sy, w, h, mask, mx, my).
        "PlgBlt" => {
            let p = read_points(memory, arg(1), 3);
            if p.len() < 3 {
                return ok(0);
            }
            let mask = (args[7] != 0).then(|| (args[7], a(8), a(9)));
            ok(plg_blt(ctx, memory, args[0], [p[0], p[1], p[2]], args[2], (a(3), a(4), a(5), a(6)), mask) as u32)
        }
        // GdiTransparentBlt (MSIMG32's TransparentBlt)(dest, x, y, w, h,
        // src, sx, sy, sw, sh, colour): a stretched copy without the
        // source's pixels of that colour; it does not mirror.
        "GdiTransparentBlt" => {
            // (Nor a source its mapping flips: Windows, #1035.)
            if a(3) < 0 || a(4) < 0 || a(8) < 0 || a(9) < 0 || source_flipped(ctx, args[5], (a(6), a(7), a(8), a(9))) {
                return ok(0);
            }
            let key = colorref_to_rgb(args[10] & 0xFF_FFFF);
            ok(blit_dcs(ctx, memory, args[0], (a(1), a(2), a(3), a(4)), args[5], (a(6), a(7), a(8), a(9)), 0xCC, Select::Transparent(key), false) as u32)
        }
        // GdiAlphaBlend (MSIMG32's AlphaBlend)(dest, x, y, w, h, src, sx,
        // sy, sw, sh, BLENDFUNCTION): the source stretched onto the
        // destination through its opacity (alpha_blend).
        "GdiAlphaBlend" => ok(alpha_blend(ctx, memory, args[0], (a(1), a(2), a(3), a(4)), args[5], (a(6), a(7), a(8), a(9)), args[10]) as u32),
        // GdiGradientFill (MSIMG32's GradientFill)(dc, TRIVERTEX array,
        // count, GRADIENT_RECT or GRADIENT_TRIANGLE array, count, mode).
        "GdiGradientFill" => ok(gradient_fill(ctx, memory, args[0], (args[1], args[2]), (args[3], args[4]), args[5]) as u32),
        "StretchDIBits" | "SetDIBitsToDevice" => {
            let (hdc, x, y, w, h) = (args[0], a(1), a(2), a(3), a(4));
            let (sx, sy, sw, sh, bits_va, info_va, usage, rop) = if name == "StretchDIBits" {
                (
                    a(5),
                    a(6),
                    a(7),
                    a(8),
                    arg(9),
                    arg(10),
                    args[11],
                    args[12],
                )
            } else {
                // (The bits and the BITMAPINFO whole, #2028.)
                (a(5), a(6), w, h, arg(9), arg(10), args[11], 0x00CC_0020)
            };
            let palette = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&hdc)
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.palette_of(&attrs)
            };
            let Some(info) = read_dib_info(memory, info_va, usage, &palette) else {
                return ok(0);
            };
            let size = if info.compression == 1 || info.compression == 2 {
                info.size_image as usize
            } else {
                info.image_size()
            };
            let bits = memory.read_bytes_at(bits_va, size).unwrap_or_default();
            let mut source = Surface::new(info.width.abs(), info.height.abs(), 24);
            // A 32-bit DIB's alpha bytes go into a destination that keeps
            // them, as a copy from a 32-bit section does (#264).
            source.alpha = info.bpp == 32 && info.masks.is_none_or(|masks| masks == STANDARD_MASKS);
            decode_dib(
                &info,
                &bits,
                &mut source,
                0,
                info.height.unsigned_abs() as usize,
            );
            if let Some(dir) = std::env::var_os("OTW_DUMP_DIBS") {
                // Debugging: each picture drawn, as a PPM file.
                static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                eprintln!("[gdi] {name} #{n}: dest ({x},{y} {w}x{h}) src ({sx},{sy} {sw}x{sh}) dib {}x{} {}bpp", info.width, info.height, info.bpp);
                let (width, height) = (info.width.abs(), info.height.abs());
                let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
                for row in 0..height {
                    for column in 0..width {
                        let c = source.get(column, row).unwrap_or_default();
                        ppm.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]);
                    }
                }
                let _ = std::fs::write(std::path::Path::new(&dir).join(format!("dib{n:04}.ppm")), ppm);
            }
            // DIB source coordinates are bottom-up for positive heights;
            // StretchDIBits' are for a top-down DIB too, and a negative
            // source extent starts one further on (`mirror::
            // dib_source`: Windows, #842).
            let stretch = name == "StretchDIBits";
            let (sx, sy) = if stretch {
                mirror::dib_source(info.height.abs(), (sx, sw), (sy, sh))
            } else {
                // (SetDIBitsToDevice's ySrc counts from the DIB's bottom
                // whether it is bottom-up or top-down: from 3 for 9 of a
                // top-down one 64 high is rows 52..61, Windows, #1035.)
                (sx, info.height.abs() - sy - sh)
            };
            // (StretchDIBits answers the DIB's scan lines, whatever it
            // drew: 8 for one 8 high stretched to 4 or to nothing.)
            let lines = if stretch { info.height.abs() } else { h.abs() };
            // (And 0, drawing nothing, for a source rectangle that lies
            // wholly outside the DIB: Windows, #863, run 50361996015,
            // measured along x.)
            if stretch {
                let span = |from: i32, extent: i32| (from.min(from + extent), from.max(from + extent));
                let ((left, right), (top, bottom)) = (span(sx, sw), span(sy, sh));
                if right <= 0 || left >= info.width.abs() || bottom <= 0 || top >= info.height.abs() {
                    return ok(0);
                }
            }
            // (SetDIBitsToDevice's picture keeps its size: only its point
            // is mapped, #1035. Mirrored and reflected on a mirrored DC,
            // #805; SetDIBitsToDevice's picture is not reflected, and
            // LAYOUT_BITMAPORIENTATIONPRESERVED changes neither: as
            // Windows, #828.)
            let place = |dctx: &DrawCtx| {
                if !stretch {
                    return dctx.blit_rect_unreflected(x, y, w, h);
                }
                let (dw, dh) = dctx.extent(x, y, w, h);
                dctx.stretch_dib_dest(x, y, dw, dh)
            };
            with_dc_drawing(ctx, memory, hdc, |dctx| Some(Reach::inside(place(dctx))), |target, dctx| {
                let fill = dctx.fill.clone();
                let params = BlitParams {
                    dest: place(dctx),
                    src_x: sx,
                    src_y: sy,
                    src_width: sw,
                    src_height: sh,
                    rop: (rop >> 16) as u8,
                    fill: &fill,
                    origin: dctx.brush_origin(),
                    dest_colors: dctx.mono,
                    src_background: 0xFFFFFF,
                };
                // (StretchDIBits shrinks and grows as StretchBlt does,
                // in the DC's mode, but for extents that differ by one:
                // Windows, #863.)
                let how = if stretch { gfx::Stretch::Gdi { mode: dctx.attrs.stretch_mode, by_one: false } } else { gfx::Stretch::Nearest };
                let changed = gfx::blit_stretch(target.surface, target.clip, Some(&source), &params, gfx::BlitSelect::All, how);
                ((), Some(changed.unwrap_or_else(|| blit_reach(target.clip, params.dest))))
            });
            ok(lines as u32)
        }
        "GetBitmapBits" => ok(get_bitmap_bits(ctx, memory, args[0], args[1] as i32, arg(2)) as u32),
        "SetBitmapBits" => ok(set_bitmap_bits(ctx, memory, args[0], args[1] as i32, arg(2)) as u32),
        "SetDIBits" => {
            // (The bits and the BITMAPINFO whole, #2028.)
            let (hdc, hbm, start, lines, bits_va, info_va, usage) = (
                args[0], args[1], args[2], args[3], arg(4), arg(5), args[6],
            );
            let palette = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&hdc)
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.palette_of(&attrs)
            };
            let Some(info) = read_dib_info(memory, info_va, usage, &palette) else {
                return ok(0);
            };
            // SetDIBits refuses a BI_BITFIELDS mask of 0, unlike
            // StretchDIBits and SetDIBitsToDevice (Wine's tests, #269).
            if info.masks.is_some_and(|(r, g, b)| r == 0 || g == 0 || b == 0) {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                return ok(0);
            }
            let size = if info.compression == 1 || info.compression == 2 {
                info.size_image as usize
            } else {
                info.stride() * lines as usize
            };
            let bits = memory.read_bytes_at(bits_va, size).unwrap_or_default();
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            // The rows the lines given are (run-length encoded bits: any).
            let height = info.height.unsigned_abs() as usize;
            let rle = info.compression == 1 || info.compression == 2;
            let last = (start as usize + lines as usize).min(height);
            let first = (start as usize).min(last);
            let rows = if info.height > 0 { height - last..height - first } else { first..last };
            let bounds = shared.gdi.bitmap_surface(hbm).map_or(Rect::default(), Surface::bounds);
            let whole = info.width.abs() >= bounds.right && bits.len() >= size;
            let reach = (!rle).then(|| Reach::filling(Rect::new(0, rows.start as i32, bounds.right, rows.end as i32), whole));
            let held = dib_part::Held::bring_in(memory, shared, hbm, &Region::from_rect(bounds), reach);
            if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&hbm) {
                // The lines given are written whole (run-length encoded
                // bits: the pixels they set).
                let width = bitmap.surface.width.max(0) as usize;
                if !rle {
                    bitmap.surface.mark_drawn(rows.start * width..rows.end * width);
                }
                decode_dib(
                    &info,
                    &bits,
                    &mut bitmap.surface,
                    start as usize,
                    lines as usize,
                );
            } else {
                return ok(0);
            }
            held.write_back(memory, shared);
            ok(lines)
        }
        "GetDIBits" => {
            // (The bits and the BITMAPINFO whole, #2028.)
            let (hdc, hbm, start, lines, bits_va, info_va, usage) = (
                args[0], args[1], args[2], args[3], arg(4), arg(5), args[6],
            );
            {
                let mut shared = ctx.shared.borrow_mut();
                sync_in(memory, &mut shared, hbm);
            }
            // The bitmap's pixels, its bits per pixel and their masks (a
            // DIB section's own; a DDB's BI_RGB ones).
            let (surface, source_bpp, source_masks) = match ctx.shared.borrow().gdi.objects.get(&hbm) {
                Some(GdiObject::Bitmap(bitmap)) => match &bitmap.dib {
                    Some(section) => (bitmap.surface.clone(), section.bpp, section.masks),
                    None => (bitmap.surface.clone(), ddb_bpp(&bitmap.surface), None),
                },
                _ => return ok(0),
            };
            let _ = hdc;
            let header_size = memory.read_u32_at(info_va).unwrap_or(40);
            let requested_bpp = memory.read_u16_at(info_va + 14).unwrap_or(0);
            if bits_va == 0 && requested_bpp == 0 {
                // Fill in the header describing the bitmap: BI_BITFIELDS
                // for 16 and 32 bits, the masks not yet (Wine's tests).
                // (A section of 8 bits or fewer still reads as a DDB:
                // GetDIBits does not give back its own colour table.)
                let bpp = if matches!(source_bpp, 16 | 32) { source_bpp } else { ddb_bpp(&surface) };
                let stride = ((surface.width as u32 * bpp as u32 + 31) / 32) * 4;
                let mut header = Vec::with_capacity(40);
                for v in [header_size, surface.width as u32, surface.height as u32] {
                    header.extend_from_slice(&v.to_le_bytes());
                }
                header.extend_from_slice(&1u16.to_le_bytes());
                header.extend_from_slice(&bpp.to_le_bytes());
                let compression = if bpp == 16 || bpp == 32 { 3u32 } else { 0 };
                for v in [compression, stride * surface.height as u32, 0, 0, 0, 0] {
                    header.extend_from_slice(&v.to_le_bytes());
                }
                let _ = memory.write_bytes_at(info_va, &header[..(header_size as usize).min(40)]);
                return ok(1);
            }
            let bpp = if requested_bpp == 0 {
                24
            } else {
                requested_bpp
            };
            let width = memory.read_u32_at(info_va + 4).unwrap_or(0) as i32;
            let height = memory.read_u32_at(info_va + 8).unwrap_or(0) as i32;
            let compression = memory.read_u32_at(info_va + 16).unwrap_or(0);
            if compression == 3 && bpp != 16 && bpp != 32 {
                return ok(0);
            }
            // The caller's header says how its pixels are laid out: a depth
            // GDI does not know, or a picture larger than any bitmap may
            // be, fails the call (0) with no buffer made for it (#348).
            if !matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32) || width < 0 || !crate::win32::gfx::surface_fits(width, height.saturating_abs()) {
                return ok(0);
            }
            // The masks GetDIBits writes where the colours start: the
            // bitmap's own (555 or 888 for BI_RGB) when it is as deep as
            // asked, whatever compression was asked for; with BI_BITFIELDS
            // and another depth the caller's masks, BI_RGB's if one is 0.
            // The pixels are laid out by them only for BI_BITFIELDS (#269).
            let masks = if usage == 0 && bpp == source_bpp && matches!(bpp, 16 | 32) {
                Some(masks_of(source_bpp, source_masks))
            } else if compression == 3 {
                let mut read = |at: u64| memory.read_u32_at(info_va + at).unwrap_or(0);
                let caller = (read(40), read(44), read(48));
                Some(if caller.0 != 0 && caller.1 != 0 && caller.2 != 0 { caller } else { masks_of(bpp, None) })
            } else {
                None
            };
            // Only where the caller has room for them: after a header
            // asking for BI_BITFIELDS (its BITMAPINFO carries three masks),
            // or in a V4/V5 header's own mask fields. A BI_RGB request's
            // BITMAPINFOHEADER may end at the first colour: Qt's 32-bit
            // GetDIBits into a 44-byte BITMAPINFO on its stack got 8 bytes
            // past it, broke the /GS cookie and NotepadNext ended with
            // 0xC0000409 when it made a message box's icon (#383).
            if let Some((r, g, b)) = masks.filter(|_| header_size >= 40 && (compression == 3 || header_size >= 52)) {
                for (at, mask) in [(40, r), (44, g), (48, b)] {
                    let _ = memory.write_u32_at(info_va + at, mask);
                }
            }
            let colors = match bpp {
                1 => {
                    if surface.is_mono() {
                        vec![0x000000, 0xFFFFFF]
                    } else {
                        // Existing table supplied by caller is honoured when non-trivial.
                        vec![0x000000, 0xFFFFFF]
                    }
                }
                4 => vga_palette(),
                8 => halftone_palette(),
                _ => Vec::new(),
            };
            let table_va = info_va + u64::from(header_size);
            // Write the colour table.
            if bpp <= 8 {
                let mut table = Vec::new();
                for (index, color) in colors.iter().enumerate() {
                    if usage == 1 {
                        table.extend_from_slice(&(index as u16).to_le_bytes());
                    } else {
                        table.extend_from_slice(&[
                            *color as u8,
                            (color >> 8) as u8,
                            (color >> 16) as u8,
                            0,
                        ]);
                    }
                }
                let _ = memory.write_bytes_at(table_va, &table);
            }
            let info = DibInfo {
                width: if width == 0 { surface.width } else { width },
                height: if height == 0 { surface.height } else { height },
                bpp,
                compression: if compression == 3 { 3 } else { 0 },
                size_image: 0,
                header_size,
                colors: colors.clone(),
                color_count: colors.len(),
                masks: if compression == 3 { masks } else { None },
                table_va,
            };
            // Update biSizeImage / biClrUsed.
            let _ = memory.write_u32_at(info_va + 20, info.image_size() as u32);
            if bits_va == 0 {
                return ok(lines);
            }
            // (No more lines than the picture has after `start`.)
            let lines = lines.min(info.height.unsigned_abs().saturating_sub(start));
            let bits = encode_dib(&info, &surface, start as usize, lines as usize);
            let _ = memory.write_bytes_at(bits_va, &bits);
            ok(lines.min(info.height.unsigned_abs().saturating_sub(start)))
        }
        "GetDIBColorTable" | "SetDIBColorTable" => {
            // (The RGBQUADs whole, #2028.)
            let (hdc, start, entries, table) =
                (args[0], args[1] as usize, args[2] as usize, arg(3));
            let bitmap = ctx
                .shared
                .borrow()
                .gdi
                .dcs
                .get(&hdc)
                .map(|dc| dc.attrs.bitmap);
            let Some(bitmap) = bitmap else {
                return ok(0);
            };
            if name == "GetDIBColorTable" {
                let colors = match ctx.shared.borrow().gdi.objects.get(&bitmap) {
                    Some(GdiObject::Bitmap(Bitmap {
                        dib: Some(section), ..
                    })) => section.colors.clone(),
                    _ => return ok(0),
                };
                let end = (start + entries).min(colors.len());
                let mut bytes = Vec::new();
                for color in colors.iter().take(end).skip(start) {
                    bytes.extend_from_slice(&[
                        *color as u8,
                        (color >> 8) as u8,
                        (color >> 16) as u8,
                        0,
                    ]);
                }
                let _ = memory.write_bytes_at(table, &bytes);
                ok(end.saturating_sub(start) as u32)
            } else {
                let bytes = memory.read_bytes_at(table, entries * 4).unwrap_or_default();
                let mut shared = ctx.shared.borrow_mut();
                let shared = &mut *shared;
                let mut changed = 0;
                if let Some(GdiObject::Bitmap(Bitmap {
                    dib: Some(section), ..
                })) = shared.gdi.objects.get_mut(&bitmap)
                {
                    for (index, chunk) in bytes.chunks_exact(4).enumerate() {
                        if let Some(slot) = section.colors.get_mut(start + index) {
                            *slot =
                                (chunk[2] as u32) << 16 | (chunk[1] as u32) << 8 | chunk[0] as u32;
                            changed += 1;
                        }
                    }
                }
                sync_in(memory, shared, bitmap);
                ok(changed)
            }
        }

        // ── Text ──
        "TextOutA" | "ExtTextOutA" | "ExtTextOutW" => {
            let (hdc, x, y) = (args[0], a(1), a(2));
            // (The rectangle, the text and the advances whole, #2028.)
            let (options, rect_va, text_va, length, dx_va) = if name == "TextOutA" {
                (0, 0, arg(3), args[4], 0)
            } else {
                (args[3], arg(4), arg(5), args[6], arg(7))
            };
            let length = length.min(4096) as usize;
            let text: Vec<u8> = if name == "ExtTextOutW" {
                memory
                    .read_bytes_at(text_va, length * 2)
                    .unwrap_or_default()
                    .chunks_exact(2)
                    .map(|c| if c[1] == 0 { c[0] } else { b'?' })
                    .collect()
            } else {
                memory.read_bytes_at(text_va, length).unwrap_or_default()
            };
            let rect = read_rect_at(memory, rect_va);
            // ETO_PDY: lpDx holds pairs, each character's x and how far
            // up the pen moves after it.
            let pdy = options & crate::win32::ttfont::ETO_PDY != 0;
            let read: Option<Vec<i32>> = if dx_va != 0 {
                memory.read_bytes_at(dx_va, length * if pdy { 8 } else { 4 }).map(|bytes| {
                    bytes
                        .chunks_exact(4)
                        .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                        .collect()
                })
            } else {
                None
            };
            let (dx, rises) = split_pdy(read, pdy);
            let mut new_pos = None;
            if std::env::var_os("OTW_TRACE_GDI").is_some() {
                eprintln!("[gdi] {name} hdc={hdc:#x} at ({x},{y}) opts={options:#x} rect={rect:?} text={:?}", String::from_utf8_lossy(&text));
            }
            let reach = |dctx: &DrawCtx| {
                let at = if dctx.attrs.text_align & 1 != 0 { dctx.attrs.pos } else { (x, y) };
                let along = dctx.raster_run_along(text.iter().map(|&b| dctx.face.advance(b)), dx.as_deref(), dctx.raster.across);
                dctx.raster_text_reach(dctx.face, at, along, rises.iter().map(|&r| i64::from(r).abs()).sum(), options, rect)
            };
            with_dc_in(ctx, memory, hdc, reach, |target, dctx| {
                if std::env::var_os("OTW_TRACE_GDI").is_some() {
                    eprintln!(
                        "[gdi]   origin={:?} bk={:06x} fg={:06x} mode={} clip={:?}",
                        dctx.origin,
                        dctx.bk_color(),
                        dctx.text_color(),
                        dctx.attrs.bk_mode,
                        target.clip.bounds()
                    );
                }
                let align = dctx.attrs.text_align;
                let (lx, ly) = if align & 1 != 0 {
                    dctx.attrs.pos
                } else {
                    (x, y)
                };
                let face = dctx.face;
                let given: Option<i32> = dx.as_ref().map(|widths| widths.iter().sum());
                // (lpDx is logical: on a scaled DC its places on the
                // device, the raster font drawn at its device size.)
                // (Where a logical unit is not a whole pixel along the
                // run, Windows' places: `raster_places`, #1391.)
                let places = dx.as_deref().and_then(|widths| raster_places(&dctx.attrs, dctx.raster.across, align, widths, pdy));
                let dx = match &places {
                    Some(p) => Some(placed_steps(p)),
                    None => dx.as_deref().map(|widths| dctx.raster.device_advances(widths)),
                };
                let width = match &dx {
                    Some(widths) => widths.iter().sum(),
                    None => run_width(dctx, &text),
                };
                // (Left to right where a mirrored DC's run lies, #805.)
                let (sx, mut sy) = dctx.text_left(lx, ly, align, width);
                let sx = places.as_ref().map_or(sx, |p| dctx.text_left(lx, ly, 0, 0).0 + p.start);
                let cell = places.as_ref().map(|p| placed_cell(p, &text.iter().enumerate().map(|(i, &b)| (i, face.advance(b))).collect::<Vec<_>>()));
                match align & 24 {
                    8 => sy -= face.height,
                    24 => sy -= face.ascent,
                    _ => {}
                }
                let opaque = rect.filter(|_| options & 2 != 0);
                let clip_rect = rect.filter(|_| options & 4 != 0);
                if let Some(r) = opaque {
                    let device = dctx.rect_rounded(r.left, r.top, r.right, r.bottom);
                    target.fill_rect(
                        device,
                        &Fill::Solid(dctx.bk_color()),
                        gfx::R2_COPYPEN,
                        (0, 0),
                        dctx.mono,
                    );
                }
                let clip = match clip_rect {
                    Some(r) => target
                        .clip
                        .intersect_rect(&dctx.rect_rounded(r.left, r.top, r.right, r.bottom)),
                    None => target.clip.clone(),
                };
                let mut sub = Target {
                    surface: target.surface,
                    clip: &clip,
                };
                text_run_cell(&mut sub, dctx, (sx, sy), &text, dx.as_deref(), &rises, cell);
                if align & 1 != 0 {
                    // (Without lpDx by the run's exact length: `run_sixteenths`, #1512.)
                    let along = given.map_or_else(|| cp::Along::Sixteenths(run_sixteenths(dctx, &text)), cp::Along::Logical);
                    let at = cp::after_text(&dctx.attrs, along, rises.iter().sum()).filter(|_| !text.is_empty());
                    new_pos = Some(at.unwrap_or_else(|| updated_pos(align, (lx, ly), dctx.raster.logical_x(width))));
                }
            });
            if let Some(pos) = new_pos {
                update_pos(ctx, hdc, pos);
            }
            ok(1)
        }
        "GetTextExtentPointA" | "GetTextExtentPoint32A" => {
            let text = memory
                .read_bytes_at(arg(1), (args[2] as usize).min(4096))
                .unwrap_or_default();
            // (No text is no extent: 0 by 0, not the font's height, #1405.
            // GetTextExtentPoint counts tmOverhang once, ...32 not, #1476.)
            let (w, h) = if text.is_empty() { (0, 0) } else { text_extent_point(ctx, args[0], &text) };
            let w = if name == "GetTextExtentPointA" && !text.is_empty() { w + dc_overhang(ctx, args[0]) } else { w };
            write_point(memory, arg(3), (w, h));
            ok(1)
        }
        "GetTextMetricsA" => {
            let font = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.dc_raster(&attrs)
            };
            let metrics = textmetric_bytes_on(&font);
            let font = font.font;
            if std::env::var_os("OTW_TRACE_GDI").is_some() {
                let height = i32::from_le_bytes([metrics[0], metrics[1], metrics[2], metrics[3]]);
                eprintln!("[gdi] GetTextMetrics dc={:#x} face={:?} height={height}", args[0], String::from_utf8_lossy(&font.face));
            }
            let _ = memory.write_bytes_at(arg(1), &metrics);
            ok(1)
        }
        "GetTextFaceA" => {
            let mut face = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                let font = shared.gdi.font(attrs.font);
                // No name or a name no font has: the font Windows maps it
                // to (measured: scripts/windows-oracle/hfont1252.c, #1252).
                match crate::win32::ttfont::mapped_face(crate::win32::fonts::db(), &shared.ttfont, &font) {
                    Some(mapped) => mapped.as_bytes().to_vec(),
                    None => font.face,
                }
            };
            if arg(2) != 0 {
                face.truncate((args[1] as usize).saturating_sub(1));
                let _ = write_cstr_at(memory, arg(2), &face);
            }
            ok(face.len() as u32 + 1)
        }
        "GetCharWidthA" => {
            let face = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.dc_raster(&attrs)
            };
            let mut bytes = Vec::new();
            for code in args[1]..=args[2].min(args[1] + 1024) {
                bytes.extend_from_slice(&face.advance(code.min(255) as u8).to_le_bytes());
            }
            let _ = memory.write_bytes_at(arg(3), &bytes);
            ok(1)
        }
        "GetTextCharset" => ok(0),
        "EnumFontFamiliesA" | "EnumFontFamiliesExA" => {
            // (The face name or LOGFONTA whole, #2028.)
            let given = arg(1);
            let filter = if name == "EnumFontFamiliesA" && given != 0 {
                Some(read_cstr_at(memory, given))
            } else if name == "EnumFontFamiliesExA" && given != 0 {
                let face = memory.read_bytes_at(given + 28, 32).unwrap_or_default();
                let end = face.iter().position(|b| *b == 0).unwrap_or(face.len());
                Some(face[..end].to_vec())
            } else {
                None
            };
            let (call, charset) = if name == "EnumFontFamiliesA" {
                (EnumCall::Families, 1)
            } else {
                (EnumCall::Ex, if given != 0 { memory.read_bytes_at(given + 23, 1).map_or(1, |b| b[0]) } else { 1 })
            };
            ok(enum_font_families(ctx, memory, &EnumRequest::new(call, filter, charset), args[2], arg(3), false))
        }

        // ── Printing ──
        "StartDocA" => ok(u32::MAX),
        "EndDoc" | "StartPage" | "EndPage" | "AbortDoc" | "SetAbortProc" => ok(0),
        "Escape" => ok(0),
        _ => None,
    }
}
