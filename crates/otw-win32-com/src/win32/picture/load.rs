//! Pictures loaded from files and streams: OleLoadPicture and its kin, the formats decoded and the icon chosen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `OleLoadPicturePath(path, caller, reserved, color, iid, &object)`.
pub(super) fn load_picture_path(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    if a[5] == 0 {
        return E_POINTER;
    }
    write_ptr(memory, a[5], 0);
    let iid = iid_at(memory, a[4]);
    if ![IID_IPICTURE, IID_IUNKNOWN, IID_IPICTUREDISP, IID_IDISPATCH].contains(&iid) {
        return E_NOINTERFACE;
    }
    let path = crate::win32::crt::wide_path(&unicode::read_wstr(memory, a[0] as u32));
    let path = path.strip_prefix(b"file:///").unwrap_or(&path).to_vec();
    let Some(bytes) = crate::win32::crt::host_path_in(ctx, &path).and_then(|p| std::fs::read(p).ok()) else {
        return CTL_E_PATHFILEACCESSERROR;
    };
    let Some(surface) = decode(&bytes) else {
        return CTL_E_INVALIDPICTURE;
    };
    let (width, height) = (surface.width, surface.height);
    let handle = gdi::insert_bitmap(ctx, surface);
    let object = create(ctx, memory, handle, width, height);
    if object == 0 {
        return E_FAIL;
    }
    let result = query_interface(memory, object, &iid, a[5]);
    release(ctx, memory, object);
    result
}

/// The picture in a file's bytes, as a bitmap surface.
fn decode(bytes: &[u8]) -> Option<crate::win32::gfx::Surface> {
    if crate::win32::jpeg::is_jpeg(bytes) {
        return crate::win32::jpeg::decode(bytes);
    }
    gdi::surface_from_bmp_file(bytes)
}

/// `OleLoadPicture(Ex)`: a picture of what `stream` holds from where it
/// is, owning its handle; KeepOriginalFormat is `!fRunmode`. `want`:
/// OleLoadPictureEx's (xSize, ySize, flags).
pub(super) fn load_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, runmode: bool, iid: u64, out: u64, want: Option<(i32, i32, u32)>) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    write_ptr(memory, out, 0);
    if stream == 0 {
        return E_POINTER;
    }
    let object = new_picture(ctx, memory, PICTYPE_UNINITIALIZED, 0, 0, (0, 0), (0, 0), true);
    if object == 0 {
        return E_OUTOFMEMORY;
    }
    let hr = load_into(ctx, memory, object, stream, want);
    if hr != S_OK {
        release(ctx, memory, object);
        return hr;
    }
    set(memory, object, Field::KeepOriginal, u32::from(!runmode));
    let iid = iid_at(memory, iid);
    let result = query_interface(memory, object, &iid, out);
    release(ctx, memory, object);
    result
}

/// What `stream` holds, from where it is, made the picture's (as
/// IPersistStream::Load does it, and OleLoadPicture with it): the bytes
/// kept, the handle owned, the old one let go, sinks told the type
/// changed.
pub(super) fn load_into(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, stream: u64, want: Option<(i32, i32, u32)>) -> u64 {
    let bytes = match read_picture_stream(ctx, memory, stream) {
        Ok(bytes) => bytes,
        Err(hr) => return hr,
    };
    let loaded = if bytes.is_empty() {
        // "lt\0\0" and a length of 0: VB6's empty picture.
        Ok(Loaded { kind: PICTYPE_NONE, handle: 0, pixels: (0, 0), size: (0, 0), xor: 0, mask: 0 })
    } else {
        decode_picture(ctx, memory, &bytes, want)
    };
    let loaded = match loaded {
        Ok(loaded) => loaded,
        Err(hr) => return hr,
    };
    free_contents(ctx, memory, object);
    for (which, value) in [
        (Field::Type, loaded.kind as u32),
        (Field::Handle, loaded.handle),
        (Field::Palette, 0),
        (Field::Width, loaded.pixels.0 as u32),
        (Field::Height, loaded.pixels.1 as u32),
        (Field::HimetricWidth, loaded.size.0 as u32),
        (Field::HimetricHeight, loaded.size.1 as u32),
        (Field::Own, 1),
        (Field::Dirty, 0),
        (Field::Xor, loaded.xor),
        (Field::Mask, loaded.mask),
    ] {
        set(memory, object, which, value);
    }
    set_data(ctx, memory, object, &bytes);
    notify(memory, object, DISPID_PICT_TYPE);
    S_OK
}

/// The bytes the picture keeps (loaded from, or last saved as).
pub(super) fn data(memory: &mut dyn GuestMemory, object: u64) -> Option<Vec<u8>> {
    let (at, len) = (get(memory, object, Field::Data), get(memory, object, Field::DataLen));
    (at != 0).then(|| memory.read_bytes_at(u64::from(at), len as usize)).flatten()
}

pub(super) fn set_data(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, bytes: &[u8]) {
    let old = get(memory, object, Field::Data);
    if old != 0 {
        ctx.shared.borrow_mut().heap.free(old);
    }
    let at = if bytes.is_empty() { 0 } else { alloc(ctx, bytes.len() as u32) };
    if at != 0 {
        let _ = memory.write_bytes_at(u64::from(at), bytes);
    }
    set(memory, object, Field::Data, at);
    set(memory, object, Field::DataLen, if at != 0 { bytes.len() as u32 } else { 0 });
}

/// IStream::Read of up to `len` bytes (method 3): its HRESULT and the
/// bytes read. OTW's own streams are read directly.
fn stream_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, len: usize) -> (u64, Vec<u8>) {
    if let Some(bytes) = crate::win32::storage::own_stream_read(ctx, memory, stream as u32, len) {
        return (S_OK, bytes);
    }
    let len = len.min(1 << 20);
    let buffer = alloc(ctx, len as u32 + 8);
    if buffer == 0 {
        return (E_OUTOFMEMORY, Vec::new());
    }
    let count_at = u64::from(buffer) + len as u64;
    let _ = memory.write_bytes_at(count_at, &[0; 4]);
    let hr = call_method(memory, stream, 3, &[u64::from(buffer), len as u64, count_at]).unwrap_or(E_FAIL);
    let got = (read_u32(memory, count_at) as usize).min(len);
    let bytes = memory.read_bytes_at(u64::from(buffer), got).unwrap_or_default();
    ctx.shared.borrow_mut().heap.free(buffer);
    (hr, bytes)
}

/// IStream::Stat's cbSize (method 12, STATFLAG_NONAME): None when Stat
/// fails.
fn stream_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Option<u64> {
    if let Some(size) = crate::win32::storage::own_stream_size(ctx, stream as u32) {
        return Some(size);
    }
    let stat = alloc(ctx, 80);
    if stat == 0 {
        return None;
    }
    let _ = memory.write_bytes_at(u64::from(stat), &[0; 80]);
    let hr = call_method(memory, stream, 12, &[u64::from(stat), 1]);
    // STATSTG: pwcsName, type, then cbSize (8-aligned).
    let at = u64::from(stat) + if memory.ptr_size() == 8 { 16 } else { 8 };
    let size = memory.read_bytes_at(at, 8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])));
    ctx.shared.borrow_mut().heap.free(stat);
    size.filter(|_| hr == Some(S_OK))
}

/// A method of a COM object (its vtable's slot `slot`), called as the
/// program's code would call it: its HRESULT.
pub(super) fn call_method(memory: &mut dyn GuestMemory, object: u64, slot: u64, args: &[u64]) -> Option<u64> {
    let vtable = read_ptr(memory, object);
    let width = u64::from(memory.ptr_size());
    let function = read_ptr(memory, vtable + slot * width);
    let mut all = vec![object];
    all.extend_from_slice(args);
    memory.call_guest_at(function, &all).map(|hr| hr & 0xFFFF_FFFF)
}

/// The picture's bytes in a stream, as Windows (and Wine's
/// OLEPictureImpl_Load) finds them: the stream's size from Stat (else
/// read to its end), any number of 8-byte "lt\0\0" + length headers
/// (VB6's), until a header that is the picture's own first bytes (a GIF,
/// BMP, JPEG, EMF, icon or cursor signature, or a length that cannot be
/// one). Empty: an empty picture.
fn read_picture_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Result<Vec<u8>, u64> {
    let size = stream_size(ctx, memory, stream);
    let mut stat_failed = size.is_none();
    let mut total = size.unwrap_or(8);
    let (mut toread, mut header_read) = (0u64, 0u64);
    let header = loop {
        let (hr, header) = stream_read(ctx, memory, stream, 8);
        if hr != S_OK || header.len() != 8 {
            return Err(if hr != S_OK { hr } else { E_FAIL });
        }
        header_read += 8;
        let first = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let length = u64::from(u32::from_le_bytes([header[4], header[5], header[6], header[7]]));
        if header.starts_with(b"lt\0\0") && (stat_failed || length + header_read <= total) {
            toread = length;
            if stat_failed {
                total = length + 8;
                stat_failed = false;
            }
            if toread == 0 {
                return Ok(Vec::new());
            }
        } else if header.starts_with(b"GIF8") || header.starts_with(b"BM") || header.starts_with(&[0xFF, 0xD8]) || matches!(first, 1 | 0x1_0000 | 0x2_0000) || length > total || length == 0 {
            toread = if toread == 0 { total.saturating_sub(8) } else { toread.saturating_sub(8) };
            break header;
        } else {
            // A header of a kind not known: its length taken.
            toread = length;
        }
    };
    let mut data = header;
    if stat_failed {
        // No size: everything to the end.
        loop {
            let (hr, chunk) = stream_read(ctx, memory, stream, 0x1_0000);
            data.extend_from_slice(&chunk);
            if hr != S_OK || chunk.is_empty() || data.len() > 256 << 20 {
                break;
            }
        }
    } else {
        let want = (toread + 8).min(256 << 20) as usize;
        while data.len() < want {
            let (hr, chunk) = stream_read(ctx, memory, stream, want - data.len());
            data.extend_from_slice(&chunk);
            if hr != S_OK || chunk.is_empty() {
                break;
            }
        }
    }
    Ok(data)
}

/// A loaded picture: its type, handle, size in pixels and in HIMETRIC,
/// and a transparent bitmap's colour bitmap and mask.
struct Loaded {
    kind: i32,
    handle: u32,
    pixels: (i32, i32),
    size: (i32, i32),
    xor: u32,
    mask: u32,
}

/// What a picture's bytes are, by their first two (as Windows tells
/// them). A PNG and a plain Windows metafile (without the placeable
/// header) are not loaded, as on Windows: E_FAIL.
fn decode_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8], want: Option<(i32, i32, u32)>) -> Result<Loaded, u64> {
    let bitmap = |surface: Option<crate::win32::gfx::Surface>| -> Result<Loaded, u64> {
        let surface = surface.ok_or(E_FAIL)?;
        let (width, height) = (surface.width, surface.height);
        let handle = gdi::insert_bitmap(ctx, surface);
        Ok(Loaded { kind: PICTYPE_BITMAP, handle, pixels: (width, height), size: (himetric(width), himetric(height)), xor: 0, mask: 0 })
    };
    match u16::from_le_bytes([bytes[0], bytes.get(1).copied().unwrap_or(0)]) {
        0x4947 => {
            let (surface, transparent) = crate::win32::gif::first_frame(bytes).ok_or(E_FAIL)?;
            let masks = transparent.iter().any(|&t| t).then(|| transparency(&surface, &transparent));
            let mut loaded = bitmap(Some(surface))?;
            if let Some((xor, mask)) = masks {
                loaded.xor = gdi::insert_bitmap(ctx, xor);
                loaded.mask = gdi::insert_bitmap(ctx, mask);
            }
            Ok(loaded)
        }
        0xD8FF => bitmap(crate::win32::jpeg::decode(bytes)),
        0x4D42 => bitmap(gdi::surface_from_bmp_file(bytes)),
        0xCDD7 => {
            let (bounds, inch) = crate::win32::wmf::placeable(bytes).ok_or(E_FAIL)?;
            let handle = crate::win32::wmf::from_bits(ctx, &bytes[crate::win32::wmf::APM_HEADER..]).ok_or(E_FAIL)?;
            let inch = i32::from(inch);
            let size = (mul_div(i32::from(bounds[2]) - i32::from(bounds[0]), 2540, inch), mul_div(i32::from(bounds[3]) - i32::from(bounds[1]), 2540, inch));
            Ok(Loaded { kind: PICTYPE_METAFILE, handle, pixels: (0, 0), size, xor: 0, mask: 0 })
        }
        0x0000 => load_icon(ctx, memory, bytes, want),
        _ => {
            let handle = crate::win32::emfdc::from_bits(ctx, bytes).ok_or(E_FAIL)?;
            let (pixels, size) = measure(ctx, memory, PICTYPE_ENHMETAFILE, handle, (0, 0));
            Ok(Loaded { kind: PICTYPE_ENHMETAFILE, handle, pixels, size, xor: 0, mask: 0 })
        }
    }
}

/// A transparent picture's colour bitmap (black where it is transparent)
/// and monochrome mask (white there, black elsewhere), as Windows (and
/// Wine) makes them for Render to draw through.
pub(super) fn transparency(surface: &crate::win32::gfx::Surface, transparent: &[bool]) -> (crate::win32::gfx::Surface, crate::win32::gfx::Surface) {
    let mut xor = surface.clone();
    let mut mask = crate::win32::gfx::Surface::new(surface.width, surface.height, 1);
    for y in 0..surface.height {
        for x in 0..surface.width {
            let clear = transparent.get((y * surface.width + x) as usize).copied().unwrap_or(false);
            if clear {
                xor.put(x, y, 0);
            }
            mask.put(x, y, if clear { 0xFF_FFFF } else { 0 });
        }
    }
    (xor, mask)
}

/// An icon file's entries: (width, height, colour bits, image bytes'
/// length and offset), 0 in the directory being 256.
fn icon_entries(bytes: &[u8]) -> Vec<(i32, i32, u16, usize, usize)> {
    let word = |at: usize| bytes.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let dword = |at: usize| bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) as usize;
    let count = usize::from(word(4));
    if count == 0 || 6 + 16 * count > bytes.len() {
        return Vec::new();
    }
    (0..count)
        .map(|i| {
            let at = 6 + 16 * i;
            let size = |b: u8| if b == 0 { 256 } else { i32::from(b) };
            let (length, offset) = (dword(at + 8), dword(at + 12));
            // The bits: the image's own header's (a PNG's: 32), else the
            // directory's, else from its colour count.
            let bits = match bytes.get(offset..offset + 16) {
                Some(head) if head.starts_with(b"\x89PNG") => 32,
                Some(head) if u32::from_le_bytes([head[0], head[1], head[2], head[3]]) == 40 => u16::from_le_bytes([head[14], head[15]]),
                _ if word(at + 6) != 0 => word(at + 6),
                _ => match bytes[at + 2] {
                    2 => 1,
                    0 => 8,
                    n if n <= 16 => 4,
                    _ => 8,
                },
            };
            (size(bytes[at]), size(bytes[at + 1]), bits, length, offset)
        })
        .collect()
}

/// An icon or cursor file's picture, made with CreateIconFromResourceEx
/// (a cursor's hotspot in front of its image). OleLoadPicture: its
/// 32-pixel-wide image if it has one, else its first, at its own size.
/// OleLoadPictureEx (`want`: xSize, ySize, flags): the image nearest the
/// size asked for (0: 32), of the most colours the flags take (two for
/// LP_MONOCHROME, 16 for LP_VGACOLOR, any for LP_COLOR and LP_DEFAULT),
/// made that size and its colours reduced to those.
fn load_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8], want: Option<(i32, i32, u32)>) -> Result<Loaded, u64> {
    let kind = bytes.get(2..4).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let entries = icon_entries(bytes);
    if entries.is_empty() {
        return Err(E_FAIL);
    }
    let entry = match want {
        None => (0..entries.len()).find(|&i| entries[i].0 == 32).unwrap_or(0),
        Some((cx, cy, flags)) => {
            let (cx, cy) = (if cx <= 0 { 32 } else { cx }, if cy <= 0 { 32 } else { cy });
            let most = if flags & LP_MONOCHROME != 0 { 1 } else if flags & LP_VGACOLOR != 0 { 4 } else { 32 };
            // Nearest in size; then the most colours up to `most`, else
            // the fewest above it.
            (0..entries.len())
                .min_by_key(|&i| {
                    let (w, h, bits, ..) = entries[i];
                    let colours = if bits <= most { i32::from(most - bits) } else { 100 + i32::from(bits) };
                    ((w - cx).abs() + (h - cy).abs(), colours)
                })
                .unwrap_or(0)
        }
    };
    let (width, height, _, length, offset) = entries[entry];
    let image = bytes.get(offset..offset.saturating_add(length)).ok_or(E_FAIL)?;
    let mut resource = Vec::with_capacity(length + 4);
    if kind == 2 {
        let at = 6 + 16 * entry;
        resource.extend_from_slice(&bytes[at + 4..at + 8]);
    }
    resource.extend_from_slice(image);
    let block = alloc(ctx, resource.len() as u32);
    if block == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let _ = memory.write_bytes_at(u64::from(block), &resource);
    let (cx, cy) = match want {
        Some((cx, cy, _)) => (if cx <= 0 { 32 } else { cx }, if cy <= 0 { 32 } else { cy }),
        None => (width, height),
    };
    let icon = api(ctx, memory, "USER32.dll", "CreateIconFromResourceEx", &[block, resource.len() as u32, u32::from(kind != 2), 0x0003_0000, cx as u32, cy as u32, 0]).unwrap_or(0);
    ctx.shared.borrow_mut().heap.free(block);
    if icon == 0 {
        return Err(E_FAIL);
    }
    if let Some((_, _, flags)) = want {
        reduce_colours(ctx, icon, flags);
    }
    Ok(Loaded { kind: PICTYPE_ICON, handle: icon, pixels: (cx, cy), size: (himetric(cx), himetric(cy)), xor: 0, mask: 0 })
}

/// The 16 colours of the VGA palette (the system palette's static ones).
pub(super) const VGA: [u32; 16] = [
    0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xC0C0C0, 0x808080, 0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
];

/// The colour of `palette` nearest `rgb` (0xRRGGBB, by the distance of
/// their channels).
pub(super) fn nearest(palette: &[u32], rgb: u32) -> u32 {
    let channels = |c: u32| [(c >> 16) as i32 & 0xFF, (c >> 8) as i32 & 0xFF, c as i32 & 0xFF];
    let want = channels(rgb);
    *palette.iter().min_by_key(|&&c| channels(c).iter().zip(want).map(|(a, b)| (a - b) * (a - b)).sum::<i32>()).unwrap_or(&rgb)
}

/// An icon's colours made black and white (LP_MONOCHROME) or the VGA
/// palette's (LP_VGACOLOR).
fn reduce_colours(ctx: &ApiContext, icon: u32, flags: u32) {
    let palette: &[u32] = if flags & LP_MONOCHROME != 0 {
        &[0, 0xFF_FFFF]
    } else if flags & LP_VGACOLOR != 0 {
        &VGA
    } else {
        return;
    };
    let mut shared = ctx.shared.borrow_mut();
    if let Some(icon) = shared.gui.icons.get_mut(&icon) {
        for image in [&mut icon.large, &mut icon.small] {
            for pixel in image.pixels.iter_mut().flatten() {
                *pixel = nearest(palette, *pixel);
            }
        }
    }
}
