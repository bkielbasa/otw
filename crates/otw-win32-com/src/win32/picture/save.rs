//! Saving a picture: SaveAsFile and IPersistStream, each type as Windows writes it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// IStream::Write of `bytes` (method 4): its HRESULT and the count
/// written. OTW's own streams are written directly.
fn stream_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, bytes: &[u8]) -> (u64, u32) {
    if let Some(written) = crate::win32::storage::own_stream_write(ctx, memory, stream as u32, bytes) {
        return (if written == bytes.len() { S_OK } else { 0x8003_0070 }, written as u32);
    }
    let buffer = alloc(ctx, bytes.len() as u32 + 8);
    if buffer == 0 {
        return (E_OUTOFMEMORY, 0);
    }
    let count_at = u64::from(buffer) + bytes.len() as u64;
    let _ = memory.write_bytes_at(u64::from(buffer), bytes);
    let _ = memory.write_bytes_at(count_at, &[0; 4]);
    let hr = call_method(memory, stream, 4, &[u64::from(buffer), bytes.len() as u64, count_at]).unwrap_or(E_FAIL);
    let written = read_u32(memory, count_at);
    ctx.shared.borrow_mut().heap.free(buffer);
    (hr, written)
}

/// The bytes the picture is saved as: those it was loaded from while
/// KeepOriginalFormat is set and it has not changed, else the picture
/// written as Windows writes its type. None for an empty picture.
fn picture_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> Result<Option<Vec<u8>>, u64> {
    let kind = get(memory, object, Field::Type) as i32;
    if matches!(kind, PICTYPE_NONE | PICTYPE_UNINITIALIZED) {
        return Ok(None);
    }
    if get(memory, object, Field::KeepOriginal) != 0 && get(memory, object, Field::Dirty) == 0 {
        if let Some(bytes) = data(memory, object) {
            return Ok(Some(bytes));
        }
    }
    let handle = get(memory, object, Field::Handle);
    let bytes = match kind {
        PICTYPE_BITMAP => serialize_bmp(ctx, memory, handle)?,
        PICTYPE_ICON => serialize_icon(ctx, memory, handle)?,
        PICTYPE_ENHMETAFILE => {
            let size = api(ctx, memory, "GDI32.dll", "GetEnhMetaFileBits", &[handle, 0, 0]).unwrap_or(0);
            guest_bytes(ctx, memory, size, |memory, at| api(ctx, memory, "GDI32.dll", "GetEnhMetaFileBits", &[handle, size, at]).unwrap_or(0))?
        }
        PICTYPE_METAFILE => {
            // A placeable metafile: its box the picture's size at 1440 a
            // inch.
            let size = api(ctx, memory, "GDI32.dll", "GetMetaFileBitsEx", &[handle, 0, 0]).unwrap_or(0);
            let bits = guest_bytes(ctx, memory, size, |memory, at| api(ctx, memory, "GDI32.dll", "GetMetaFileBitsEx", &[handle, size, at]).unwrap_or(0))?;
            let twips = |himetric: u32| mul_div(himetric as i32, 1440, 2540).clamp(0, 0x7FFF) as i16;
            let bounds = [0, 0, twips(get(memory, object, Field::HimetricWidth)), twips(get(memory, object, Field::HimetricHeight))];
            let mut file = crate::win32::wmf::placeable_header(bounds, 1440);
            file.extend(bits);
            file
        }
        _ => return Err(E_NOTIMPL),
    };
    Ok(Some(bytes))
}

/// `size` bytes a GDI call writes at a guest address (`fill`: the count
/// it wrote): E_FAIL when there are none.
fn guest_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u32, fill: impl FnOnce(&mut dyn GuestMemory, u32) -> u32) -> Result<Vec<u8>, u64> {
    if size == 0 {
        return Err(E_FAIL);
    }
    let at = alloc(ctx, size);
    if at == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let got = fill(memory, at);
    let bytes = memory.read_bytes_at(u64::from(at), size as usize);
    ctx.shared.borrow_mut().heap.free(at);
    match bytes {
        Some(bytes) if got == size => Ok(bytes),
        _ => Err(E_FAIL),
    }
}

/// A bitmap as a .bmp file, as Windows (and Wine's serializeBMP) writes
/// it: a BITMAPINFOHEADER, the colour table and the rows GetDIBits gives
/// in the bitmap's own depth, a 16 or 32-bit bitmap as a 24-bit one.
fn serialize_bmp(ctx: &ApiContext, memory: &mut dyn GuestMemory, bitmap: u32) -> Result<Vec<u8>, u64> {
    let gdi = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| api(ctx, memory, "GDI32.dll", name, args).unwrap_or(0);
    let block = alloc(ctx, 40 + 1024 + 32);
    if block == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let (info, bm) = (block, block + 40 + 1024);
    let _ = memory.write_bytes_at(u64::from(block), &[0; 40 + 1024 + 32]);
    let size = if memory.ptr_size() == 8 { 32 } else { 24 };
    let result = (|| {
        if gdi(memory, "GetObjectW", &[bitmap, size, bm]) == 0 {
            return Err(E_INVALIDARG);
        }
        let (width, height) = (read_u32(memory, u64::from(bm) + 4), read_u32(memory, u64::from(bm) + 8) as i32);
        let bits = memory.read_bytes_at(u64::from(bm) + 18, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        let bits = match bits {
            1 | 4 | 8 | 24 => bits,
            _ => 24,
        };
        let entries = if bits <= 8 { 1usize << bits } else { 0 };
        let stride = (width * u32::from(bits)).div_ceil(32) * 4;
        let image = stride * height.unsigned_abs();
        let mut header = Vec::with_capacity(40);
        for v in [40, width, height as u32] {
            header.extend_from_slice(&v.to_le_bytes());
        }
        header.extend_from_slice(&1u16.to_le_bytes());
        header.extend_from_slice(&bits.to_le_bytes());
        for v in [0, image, 0, 0, 0, 0] {
            header.extend_from_slice(&v.to_le_bytes());
        }
        let _ = memory.write_bytes_at(u64::from(info), &header);
        let rows = guest_bytes(ctx, memory, image, |memory, at| if gdi(memory, "GetDIBits", &[0, bitmap, 0, height.unsigned_abs(), at, info, 0]) != 0 { image } else { 0 })?;
        let table = memory.read_bytes_at(u64::from(info) + 40, 4 * entries).unwrap_or_default();
        let offset = 14 + 40 + table.len() as u32;
        let mut file = Vec::with_capacity(offset as usize + rows.len());
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&(offset + rows.len() as u32).to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&offset.to_le_bytes());
        file.extend_from_slice(&header);
        file.extend_from_slice(&table);
        file.extend_from_slice(&rows);
        Ok(file)
    })();
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// One of OTW's icons as a .ico file of its image: 32 bits a pixel, a
/// transparent pixel black in the colours and set in the mask.
fn icon_image_file(image: &crate::win32::icon::IconImage) -> Vec<u8> {
    let (width, height) = (image.width as u32, image.height as u32);
    let mask_line = width.div_ceil(32) * 4;
    let (colours, mask) = (width * height * 4, mask_line * height);
    let mut file = vec![0, 0, 1, 0, 1, 0, width as u8, height as u8, 0, 0];
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&32u16.to_le_bytes());
    file.extend_from_slice(&(40 + colours + mask).to_le_bytes());
    file.extend_from_slice(&22u32.to_le_bytes());
    for v in [40, width, 2 * height] {
        file.extend_from_slice(&v.to_le_bytes());
    }
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&32u16.to_le_bytes());
    for v in [0, colours + mask, 0, 0, 0, 0] {
        file.extend_from_slice(&v.to_le_bytes());
    }
    let pixel = |x: u32, y: u32| image.pixels.get((y * width + x) as usize).copied().flatten();
    for y in (0..height).rev() {
        for x in 0..width {
            let rgb = pixel(x, y);
            let c = rgb.unwrap_or(0);
            file.extend_from_slice(&[c as u8, (c >> 8) as u8, (c >> 16) as u8, if rgb.is_some() { 0xFF } else { 0 }]);
        }
    }
    for y in (0..height).rev() {
        let mut line = vec![0u8; mask_line as usize];
        for x in 0..width {
            if pixel(x, y).is_none() {
                line[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        file.extend_from_slice(&line);
    }
    file
}

/// An icon as a .ico file of one image: OTW's own icons from their
/// image, others as Wine's serializeIcon writes
/// it: the directory, the colour bitmap's header (its height doubled),
/// colour table, rows, then the mask's rows.
fn serialize_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, icon: u32) -> Result<Vec<u8>, u64> {
    if let Some(image) = ctx.shared.borrow().gui.icons.get(&icon).map(|i| i.large.clone()) {
        return Ok(icon_image_file(&image));
    }
    let gdi = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| api(ctx, memory, "GDI32.dll", name, args).unwrap_or(0);
    let ptr = memory.ptr_size();
    let block = alloc(ctx, 40 + 1024 + 32);
    if block == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let (info, icon_info) = (block, block + 40 + 1024);
    let _ = memory.write_bytes_at(u64::from(block), &[0; 40 + 1024 + 32]);
    let result = (|| {
        if api(ctx, memory, "USER32.dll", "GetIconInfo", &[icon, icon_info]).unwrap_or(0) == 0 {
            return Err(E_FAIL);
        }
        let mask_at = u64::from(icon_info) + if ptr == 8 { 16 } else { 12 };
        let (mask, colour) = (read_ptr(memory, mask_at) as u32, read_ptr(memory, mask_at + u64::from(ptr)) as u32);
        let file = (|| {
            if colour == 0 {
                return Err(E_FAIL);
            }
            let _ = memory.write_bytes_at(u64::from(info), &40u32.to_le_bytes());
            if gdi(memory, "GetDIBits", &[0, colour, 0, 0, 0, info, 0]) == 0 {
                return Err(E_FAIL);
            }
            let mut header = memory.read_bytes_at(u64::from(info), 40).unwrap_or_default();
            let field = |h: &[u8], at: usize| u32::from_le_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
            let (width, height) = (field(&header, 4), (field(&header, 8) as i32).unsigned_abs());
            let bits = u16::from_le_bytes([header[14], header[15]]);
            let compression = field(&header, 16);
            let entries = match bits {
                16 | 32 if compression == 3 => 3,
                24 | 16 | 32 => (field(&header, 32) as usize).min(256),
                b if b <= 8 => 1usize << b,
                _ => 0,
            };
            let stride = (width * u32::from(bits)).div_ceil(32) * 4;
            let image = match field(&header, 20) {
                0 => stride * height,
                n => n,
            };
            let mask_line = width.div_ceil(32) * 4;
            let rows = guest_bytes(ctx, memory, image, |memory, at| if gdi(memory, "GetDIBits", &[0, colour, 0, height, at, info, 0]) != 0 { image } else { 0 })?;
            let table = memory.read_bytes_at(u64::from(info) + 40, 4 * entries).unwrap_or_default();
            // The mask, one bit a pixel.
            let _ = memory.write_bytes_at(u64::from(info), &[0; 40 + 1024]);
            let _ = memory.write_bytes_at(u64::from(info), &40u32.to_le_bytes());
            let _ = memory.write_bytes_at(u64::from(info) + 4, &width.to_le_bytes());
            let _ = memory.write_bytes_at(u64::from(info) + 8, &height.to_le_bytes());
            let _ = memory.write_bytes_at(u64::from(info) + 12, &[1, 0, 1, 0]);
            let _ = memory.write_bytes_at(u64::from(info) + 16, &[0; 24]);
            let size = mask_line * height;
            let mask_rows = guest_bytes(ctx, memory, size, |memory, at| if gdi(memory, "GetDIBits", &[0, mask, 0, height, at, info, 0]) != 0 { size } else { 0 }).unwrap_or_else(|_| vec![0; size as usize]);
            // The header as the icon's image has it.
            header[20..24].copy_from_slice(&(image + size).to_le_bytes());
            header[8..12].copy_from_slice(&(2 * height).to_le_bytes());
            let dib = 40 + table.len() + rows.len() + mask_rows.len();
            let mut file = Vec::with_capacity(22 + dib);
            file.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
            file.push(width as u8);
            file.push(height as u8);
            file.push(if bits < 8 { 1u8 << bits } else { 0 });
            file.push(0);
            file.extend_from_slice(&1u16.to_le_bytes());
            file.extend_from_slice(&bits.to_le_bytes());
            file.extend_from_slice(&(dib as u32).to_le_bytes());
            file.extend_from_slice(&22u32.to_le_bytes());
            file.extend_from_slice(&header);
            file.extend_from_slice(&table);
            file.extend_from_slice(&rows);
            file.extend_from_slice(&mask_rows);
            Ok(file)
        })();
        for bitmap in [mask, colour] {
            if bitmap != 0 {
                gdi(memory, "DeleteObject", &[bitmap]);
            }
        }
        file
    })();
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// `IPicture::SaveAsFile(stream, fSaveMemCopy, &size)`: the picture's
/// bytes written as they are (no header), as Windows does: nothing for
/// an empty picture; without fSaveMemCopy, only the bytes it was loaded
/// from (E_FAIL for a picture made from a handle, as Wine's tests find
/// on Windows).
pub(super) fn save_as_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, stream: u64, mem_copy: bool, size: u64) -> u64 {
    let kind = get(memory, object, Field::Type) as i32;
    if matches!(kind, PICTYPE_NONE | PICTYPE_UNINITIALIZED) {
        return S_OK;
    }
    if stream == 0 {
        return E_POINTER;
    }
    let bytes = if mem_copy {
        match picture_bytes(ctx, memory, object) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return S_OK,
            Err(hr) => return hr,
        }
    } else {
        match data(memory, object).filter(|_| get(memory, object, Field::Dirty) == 0) {
            Some(bytes) => bytes,
            None => return E_FAIL,
        }
    };
    let (hr, written) = stream_write(ctx, memory, stream, &bytes);
    if hr == S_OK && size != 0 {
        let _ = memory.write_bytes_at(size, &written.to_le_bytes());
    }
    hr
}

/// IPersistStream's methods.
pub(super) fn persist_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, method: &str, a: &[u64]) -> u64 {
    match method {
        "QueryInterface" => {
            let iid = iid_at(memory, a[1]);
            query_interface(memory, object, &iid, a[2])
        }
        "AddRef" => u64::from(add_ref(memory, object)),
        "Release" => u64::from(release(ctx, memory, object)),
        "GetClassID" => {
            if a[1] == 0 {
                return E_POINTER;
            }
            let _ = memory.write_bytes_at(a[1], &CLSID_STDPICTURE);
            S_OK
        }
        "IsDirty" => {
            if get(memory, object, Field::Dirty) != 0 {
                S_OK
            } else {
                S_FALSE
            }
        }
        // (this, stream)
        "Load" => {
            if a[1] == 0 {
                return E_POINTER;
            }
            load_into(ctx, memory, object, a[1], None)
        }
        // (this, stream, fClearDirty): "lt\0\0", the length, the bytes.
        "Save" => {
            if a[1] == 0 {
                return E_POINTER;
            }
            let bytes = match picture_bytes(ctx, memory, object) {
                Ok(bytes) => bytes.unwrap_or_default(),
                Err(hr) => return hr,
            };
            let mut out = LT.to_vec();
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(&bytes);
            let (hr, _) = stream_write(ctx, memory, a[1], &out);
            if hr == S_OK && a[2] as u32 != 0 {
                set(memory, object, Field::Dirty, 0);
            }
            hr
        }
        // (this, &size): the bytes Save writes.
        "GetSizeMax" => {
            if a[1] == 0 {
                return E_INVALIDARG;
            }
            let size = match picture_bytes(ctx, memory, object) {
                Ok(bytes) => bytes.map_or(0, |b| b.len()),
                Err(hr) => return hr,
            };
            let _ = memory.write_bytes_at(a[1], &(size as u64 + 8).to_le_bytes());
            S_OK
        }
        _ => E_NOTIMPL,
    }
}
