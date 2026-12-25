//! Pixel transfer: images unpacked from guest memory or the pixel unpack buffer into texels and uploads, and read back packed (glReadPixels, glGetTexImage).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const GL_PIXEL_PACK_BUFFER: u32 = 0x88EB;
const GL_PIXEL_UNPACK_BUFFER: u32 = 0x88EC;

/// The buffer object bound to GL_PIXEL_UNPACK_BUFFER (`unpack`) or
/// GL_PIXEL_PACK_BUFFER; 0: none, pixels are in client memory.
pub(in crate::win32::opengl) fn pixel_buffer(c: &Context, unpack: bool) -> u32 {
    c.other_buffers.get(&if unpack { GL_PIXEL_UNPACK_BUFFER } else { GL_PIXEL_PACK_BUFFER }).copied().unwrap_or(0)
}

/// Whether `span` bytes at `offset` of pixel buffer `buffer` may be
/// read or written (OpenGL 2.1 sections 3.6.1 and 4.3.2, the errors of
/// ARB_pixel_buffer_object): GL_INVALID_OPERATION while it is mapped
/// (section 2.9; Mesa's "PBO is mapped"), when the span passes the end
/// of its data, or when the offset is not a multiple of `unit`, the
/// type's size in table 3.5 (None: data in bytes, glBitmap's,
/// glPolygonStipple's and compressed images', which have no such rule).
pub(in crate::win32::opengl) fn check_pixel_buffer(c: &Context, buffer: u32, offset: impl Into<u64>, span: usize, unit: Option<usize>) -> Result<(), u32> {
    // (The offset whole: one above 4 GiB is past any buffer's end, where
    // its low half may be inside it, #2226.)
    let offset = usize::try_from(offset.into()).unwrap_or(usize::MAX);
    let Some(b) = c.objects.buffers.get(&buffer) else { return Err(gl::GL_INVALID_OPERATION) };
    let misaligned = unit.is_some_and(|u| u > 1 && offset % u != 0);
    if b.mapped.is_some() || misaligned || offset.saturating_add(span) > b.data.len() {
        return Err(gl::GL_INVALID_OPERATION);
    }
    Ok(())
}

/// The size table 3.5 gives `kind` for a pixel buffer's offset rule
/// (None: GL_BITMAP, in bytes).
pub(in crate::win32::opengl) fn pixel_unit(kind: u32) -> Option<usize> {
    super::super::packing::element_size(kind).filter(|&s| s > 0).map(|s| s as usize)
}

/// `len` bytes an unpack reads at `at`: from the bound
/// GL_PIXEL_UNPACK_BUFFER, `at` an offset into it (section 3.6.1: a
/// null pointer is offset 0 there), else from memory (None: a null
/// pointer or memory that cannot be read, no data). Err: the pixel
/// buffer's error (`check_pixel_buffer`); the call then does nothing.
pub(in crate::win32::opengl) fn unpack_raw(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, at: impl Into<u64>, len: usize, unit: Option<usize>) -> Result<Option<Vec<u8>>, u32> {
    // (The pointer whole: pixels above 4 GiB were read at the low half,
    // #2226.)
    let at: u64 = at.into();
    let from_buffer = with_current(ctx, thread, |c, _| -> Result<Option<Vec<u8>>, u32> {
        let b = pixel_buffer(c, true);
        if b == 0 {
            return Ok(None);
        }
        check_pixel_buffer(c, b, at, len, unit)?;
        Ok(c.objects.buffers.get(&b).map(|buffer| buffer.data[at as usize..at as usize + len].to_vec()))
    })
    .unwrap_or(Ok(None))?;
    if from_buffer.is_some() {
        return Ok(from_buffer);
    }
    if at == 0 {
        return Ok(None);
    }
    Ok(if len == 0 { Some(Vec::new()) } else { memory.read_bytes_at(at, len) })
}

/// The bytes `unpack` reads at `pixels` (`unpack_raw` of its span), in
/// the machine's byte order (GL_UNPACK_SWAP_BYTES).
pub(in crate::win32::opengl) fn unpack_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, unpack: &super::super::packing::Unpack, pixels: impl Into<u64>) -> Result<Option<Vec<u8>>, u32> {
    let mut bytes = unpack_raw(ctx, memory, thread, pixels, unpack.span(), pixel_unit(unpack.kind))?;
    if let Some(bytes) = bytes.as_mut() {
        unpack.prepare(bytes);
    }
    Ok(bytes)
}

/// The unpack modes of the thread's context (the defaults without one).
pub(in crate::win32::opengl) fn unpack_store(ctx: &ApiContext, thread: u32) -> super::super::packing::PixelStore {
    with_current(ctx, thread, |_, client| client.unpack).unwrap_or_default()
}

/// Texels of `unpack` in client memory at `at` (never a pixel buffer:
/// GLU's own reads), in OpenGL's order as 0xAARRGGBB.
pub(in crate::win32::opengl) fn read_texels(memory: &mut dyn GuestMemory, at: impl Into<u64>, unpack: &super::super::packing::Unpack, internal: u32) -> Vec<u32> {
    let at: u64 = at.into();
    let mut bytes = (at != 0).then(|| memory.read_bytes_at(at, unpack.span())).flatten();
    if let Some(bytes) = bytes.as_mut() {
        unpack.prepare(bytes);
    }
    texels_of(bytes.as_deref(), unpack, internal)
}

/// Uploads of at least this many bytes are read and converted without the
/// process's lock (`unpack_texels`); for less, giving the lock up and
/// taking it back costs more than it saves.
const UNLOCKED_UPLOAD_BYTES: usize = 64 * 1024;

/// The texels an upload (glTexImage, glTexSubImage, glDrawPixels) reads
/// at `pixels` under the unpack modes, from a pixel buffer when one is
/// bound. `unlocked`: a large one from memory is read and converted
/// without the process's lock where the memory can be read so
/// (`GuestMemory::read_bytes_unlocked`): a video's frame is three planes
/// of a 1080p picture, 1.5 ms of vlc.exe's lock each, every 33 ms, while
/// its decoder threads waited for the lock to allocate their next picture
/// (#202). The program's pixels are its own memory: another of its
/// threads changing them meanwhile is a race in the program, as on
/// Windows.
#[allow(clippy::too_many_arguments)]
pub(in crate::win32::opengl) fn unpack_texels(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, pixels: impl Into<u64>, unpack: &super::super::packing::Unpack, internal: u32, unlocked: bool) -> Result<Vec<u32>, u32> {
    let pixels: u64 = pixels.into();
    if too_many_texels(unpack.size) || !texels_available(unpack.size.iter().map(|&v| v.max(1) as usize).product()) {
        return Err(gl::GL_OUT_OF_MEMORY);
    }
    let span = unpack.span();
    let buffer = with_current(ctx, thread, |c, _| pixel_buffer(c, true)).unwrap_or(0);
    // (The unlocked read takes an address below 4 GiB; pixels above it are
    // read whole with the lock, below.)
    if let Some(low) = u32::try_from(pixels).ok().filter(|&low| unlocked && buffer == 0 && low != 0 && span >= UNLOCKED_UPLOAD_BYTES) {
        let converted = crate::win32::slow::rendering(ctx, || {
            let mut bytes = memory.read_bytes_unlocked(low, span)?;
            unpack.prepare(&mut bytes);
            Some(texels_of(Some(&bytes), unpack, internal))
        });
        if let Some(texels) = converted {
            return Ok(texels);
        }
    }
    let bytes = unpack_bytes(ctx, memory, thread, unpack, pixels)?;
    Ok(texels_of(bytes.as_deref(), unpack, internal))
}

/// Texels of `unpack` in `bytes` (its span from the pointer, already
/// swapped; None: no data, white) as 0xAARRGGBB, x fastest, then rows,
/// then images; each group where `packing::Layout::offset` puts it, so
/// every unpack mode counts (section 3.6.4, the mirror of the pack path).
/// The most texels an image a program uploads or draws may have: 64 Mi,
/// GL_MAX_TEXTURE_SIZE squared (256 MiB of texels). A 2D array at the
/// advertised limits is 8192 x 8192 x 256, 16 Gi texels made several
/// times over (their count wrapped in u32 too, #351); past it is
/// GL_OUT_OF_MEMORY.
pub const TEXELS_LARGEST: usize = (super::super::proxy::MAX_TEXTURE_SIZE as usize).pow(2);

/// Whether memory for `count` texels is to be had: a failed allocation
/// is GL_OUT_OF_MEMORY, not a panic or an abort. (The reservation is
/// untouched address space, handed back at once.)
pub(in crate::win32::opengl) fn texels_available(count: usize) -> bool {
    Vec::<u32>::new().try_reserve_exact(count).is_ok()
}

pub(in crate::win32::opengl) fn too_many_texels(size: [u32; 3]) -> bool {
    size.iter().fold(1usize, |n, &v| n.saturating_mul(v.max(1) as usize)) > TEXELS_LARGEST
}

pub(in crate::win32::opengl) fn texels_of(bytes: Option<&[u8]>, unpack: &super::super::packing::Unpack, internal: u32) -> Vec<u32> {
    let [width, height, depth] = unpack.size;
    let count = width as usize * height as usize * depth as usize;
    let kind = unpack.kind;
    let layout = unpack.layout();
    let components = super::super::packing::components(unpack.format).unwrap_or(1);
    let format = super::super::textures::plain_format(unpack.format);
    let packed = super::super::packing::packed(kind);
    let texel_size = layout.group;
    let Some(bytes) = bytes else {
        return vec![0xFFFF_FFFF; count];
    };
    // Depth and stencil: depth as grey (what a depth texture samples).
    if super::super::packing::is_depth_stencil_type(kind) {
        return unpack.depth_stencil(bytes).into_iter().map(|(d, _)| crate::win32::raster::pack_argb([d, d, d, 1.0])).collect();
    }
    let mut out = Vec::with_capacity(count);
    let component = |offset: usize| -> f32 {
        let b = |i: usize| bytes.get(offset + i).copied().unwrap_or(0);
        match kind {
            GL_FLOAT => f32::from_le_bytes([b(0), b(1), b(2), b(3)]),
            0x140B => super::super::objects::half(u16::from_le_bytes([b(0), b(1)])), // GL_HALF_FLOAT
            // Table 2.9: c / (2^31 - 1) and c / (2^32 - 1), as the
            // other integer types.
            GL_INT => (f64::from(i32::from_le_bytes([b(0), b(1), b(2), b(3)])) / 2_147_483_647.0) as f32,
            GL_UNSIGNED_INT => (f64::from(u32::from_le_bytes([b(0), b(1), b(2), b(3)])) / 4_294_967_295.0) as f32,
            GL_SHORT => i16::from_le_bytes([b(0), b(1)]) as f32 / 32767.0,
            GL_UNSIGNED_SHORT => u16::from_le_bytes([b(0), b(1)]) as f32 / 65535.0,
            GL_BYTE => (b(0) as i8 as f32 / 127.0).max(0.0),
            _ => b(0) as f32 / 255.0,
        }
    };
    // An internal format without alpha drops it.
    let opaque = matches!(internal, 3 | 0x1907 | 0x8051 | 0x1909 | 1);
    // Bytes (what video and most pictures are): straight into ARGB, with
    // no conversion to floats and back. A video's frame is three million
    // texels; converted one by one through floats (and a Vec for each)
    // its upload took 210 ms on bare metal (#161).
    if kind == GL_UNSIGNED_BYTE {
        // Luminance (each plane of a YUV frame): a byte a texel.
        let luminance = format == 0x1909;
        for z in 0..depth {
            for row in 0..height {
                let start = layout.offset(0, row, z) as usize;
                let Some(line) = bytes.get(start..start + (width * texel_size) as usize) else {
                    out.resize(count, 0xFFFF_FFFF);
                    return out;
                };
                if luminance {
                    out.extend(line.iter().map(|&l| 0xFF00_0000 | u32::from(l) * 0x01_01_01));
                    continue;
                }
                out.extend(line.chunks_exact(texel_size as usize).map(|c| {
                    let [r, g, b, a] = arrange(format, |i| c.get(i).copied().unwrap_or(0), 0xFF, 0);
                    u32::from_be_bytes([if opaque { 0xFF } else { a }, r, g, b])
                }));
            }
        }
        return out;
    }
    let size = super::super::packing::element_size(kind).unwrap_or(1);
    for (x, y, z) in super::super::packing::positions(unpack.size) {
        let base = layout.offset(x, y, z) as usize;
        // A packed texel's components, first one first (tables 3.9-3.11).
        let fields = packed.map(|p| {
            let b = |i: usize| if i < p.bytes as usize { bytes.get(base + i).copied().unwrap_or(0) } else { 0 };
            p.unpack(u32::from_le_bytes([b(0), b(1), b(2), b(3)]))
        });
        let c = |i: usize| {
            if let Some(fields) = fields {
                fields[i.min(3)]
            } else if i < components as usize {
                component(base + i * size as usize)
            } else {
                0.0
            }
        };
        let rgba = arrange(format, c, 1.0, 0.0);
        let rgba = if opaque { [rgba[0], rgba[1], rgba[2], 1.0] } else { rgba };
        out.push(crate::win32::raster::pack_argb(rgba));
    }
    out
}

/// A texel's red, green, blue and alpha from its components `c` in
/// `format`'s order (`one` and `zero`: full and none).
fn arrange<T: Copy>(format: u32, c: impl Fn(usize) -> T, one: T, zero: T) -> [T; 4] {
    match format {
        0x1907 => [c(0), c(1), c(2), one],
        0x80E0 => [c(2), c(1), c(0), one],
        0x1908 => [c(0), c(1), c(2), c(3)],
        0x80E1 => [c(2), c(1), c(0), c(3)],
        0x190A => [c(0), c(0), c(0), c(1)],
        0x1906 => [one, one, one, c(0)],   // GL_ALPHA
        0x1903 => [c(0), zero, zero, one], // GL_RED
        0x8227 => [c(0), c(1), zero, one], // GL_RG
        0x1904 => [zero, c(0), zero, one], // GL_GREEN
        0x1905 => [zero, zero, c(0), one], // GL_BLUE
        _ => [c(0), c(0), c(0), one],      // GL_LUMINANCE
    }
}

/// Where a pack of `span` bytes of `kind` at `out` goes (OpenGL 2.1
/// section 4.3.2): the bound GL_PIXEL_PACK_BUFFER, `out` an offset into
/// it, checked as `check_pixel_buffer` says; 0: client memory.
pub(super) fn pack_buffer(c: &Context, out: impl Into<u64>, span: usize, kind: u32) -> Result<u32, u32> {
    let buffer = pixel_buffer(c, false);
    if buffer != 0 {
        check_pixel_buffer(c, buffer, out, span, pixel_unit(kind))?;
    }
    Ok(buffer)
}

/// Pack at `out` as `pack` lays groups out, into pixel buffer `buffer`
/// at offset `out` (`pack_buffer`) or client memory: the span the block
/// reaches is read, `fill` writes the groups into it, and it is written
/// back (what lies between groups, the skipped pixels and rows and the
/// alignment's padding, stays as it was).
pub(super) fn write_packed(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, out: impl Into<u64>, buffer: u32, span: usize, fill: impl FnOnce(&mut [u8])) {
    // (Where it goes whole: a block above 4 GiB was written at its low
    // half, #2226.)
    let out: u64 = out.into();
    if span == 0 {
        return;
    }
    if buffer != 0 {
        with_current(ctx, thread, |c, _| {
            let start = usize::try_from(out).unwrap_or(usize::MAX);
            if let Some(slot) = c.objects.buffers.get_mut(&buffer).and_then(|b| b.data.get_mut(start..start.saturating_add(span))) {
                fill(slot);
            }
        });
        return;
    }
    if out == 0 {
        return;
    }
    // (Memory the program does not have is not written: its span was
    // made as zeros first, any size, #351.)
    let Some(mut bytes) = memory.read_bytes_at(out, span) else { return };
    fill(&mut bytes);
    let _ = memory.write_bytes_at(out, &bytes);
}

/// What glReadPixels packs: colour (or depth) groups, indices, or
/// depth and stencil pairs.
enum ReadValues {
    Colors(Vec<[super::super::packing::Value; 4]>),
    Indices(Vec<i64>),
    DepthStencil(Vec<(f32, i64)>),
}

/// glReadPixels (OpenGL 2.1 section 4.3.2): the pixels of the read
/// buffer (or depth, or stencil, or with GL 3.0's GL_DEPTH_STENCIL both)
/// through the pixel transfer, converted to `format` (luminance the sum
/// R + G + B) and packed as `kind` under the GL_PACK_* modes
/// (`packing`), into client memory or the pixel pack buffer.
pub(super) fn read_pixels(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, a: &Args) {
    use super::super::packing::{self, Pack, Value};
    let (x, y, w, h, format, kind, out) = (a.i(0), a.i(1), a.i(2), a.i(3), a.u(4), a.u(5), a.p(6));
    let read = with_current(ctx, thread, |c, client| {
        if w < 0 || h < 0 {
            c.set_error(gl::GL_INVALID_VALUE);
            return None;
        }
        if let Err(error) = packing::check(format, kind) {
            c.set_error(error);
            return None;
        }
        // An RGBA framebuffer has no colour indices, and its colour
        // buffers are not integer ones.
        let (plain, integer) = packing::plain(format);
        if plain == packing::GL_COLOR_INDEX || integer {
            c.set_error(gl::GL_INVALID_OPERATION);
            return None;
        }
        let (w, h) = (w as u32, h as u32);
        // (Each pixel's value is made before it is packed: w * h was
        // unbounded, #351.)
        if too_many_texels([w, h, 1]) {
            c.set_error(gl::GL_OUT_OF_MEMORY);
            return None;
        }
        let span = Pack { store: &client.pack, size: [w, h, 1], format, kind, three_d: false }.span();
        let buffer = match pack_buffer(c, out, span, kind) {
            Ok(buffer) => buffer,
            Err(error) => {
                c.set_error(error);
                return None;
            }
        };
        let at = |row: u32, column: u32| (x + column as i32, y + row as i32);
        let positions = || (0..h).flat_map(move |row| (0..w).map(move |column| at(row, column)));
        if matches!(plain, packing::GL_STENCIL_INDEX | packing::GL_DEPTH_STENCIL) {
            // Through the index shift and offset and, with
            // GL_MAP_STENCIL, S_TO_S (as Mesa does for both).
            c.ensure_stencil();
            // The read framebuffer's (#343).
            let stencil = |c: &Context, px: i32, py: i32| c.pixel_maps.stencil(i64::from(c.read_depth_stencil(px, py).map_or(0, |v| v.1)));
            let values = if plain == packing::GL_DEPTH_STENCIL {
                ReadValues::DepthStencil(positions().map(|(px, py)| (c.pixel_maps.depth(c.read_depth_stencil(px, py).map_or(0.0, |v| v.0)), stencil(c, px, py))).collect())
            } else {
                ReadValues::Indices(positions().map(|(px, py)| stencil(c, px, py)).collect())
            };
            return Some((client.pack, buffer, span, values));
        }
        // The pixel transfer (scale, bias, colour maps) when it changes
        // anything.
        let transfer = !c.transfer_is_identity();
        let groups = positions()
            .map(|(px, py)| {
                let rgba = if plain == packing::GL_DEPTH_COMPONENT {
                    // Through GL_DEPTH_SCALE and GL_DEPTH_BIAS.
                    let d = c.pixel_maps.depth(c.read_depth_stencil(px, py).map_or(0.0, |v| v.0));
                    [d, d, d, d]
                } else {
                    let p = c.read(px, py).unwrap_or([0.0; 4]);
                    if transfer {
                        c.transfer(p)
                    } else {
                        p
                    }
                };
                // Section 4.3.2's "Conversion to L": L = R + G + B.
                let (values, _) = packing::select(format, rgba, true);
                values.map(Value::Norm)
            })
            .collect();
        Some((client.pack, buffer, span, ReadValues::Colors(groups)))
    })
    .flatten();
    let Some((store, buffer, span, values)) = read else { return };
    let pack = Pack { store: &store, size: [w as u32, h as u32, 1], format, kind, three_d: false };
    write_packed(ctx, memory, thread, out, buffer, span, |bytes| match values {
        ReadValues::Colors(groups) => pack.colors(bytes, groups.into_iter(), true),
        ReadValues::Indices(indices) => pack.indices(bytes, indices.into_iter()),
        ReadValues::DepthStencil(pairs) => pack.depth_stencil(bytes, pairs.into_iter()),
    });
}

/// glGetCompressedTexImage (OpenGL 2.1 section 6.1.4, #328): level
/// `level` of the texture bound to `target` (a cube map's face by its
/// own; a 3D texture's or an array's layers one after another) as the
/// blocks of its compressed internal format, GL_TEXTURE_COMPRESSED_IMAGE_SIZE
/// bytes of them, into client memory or the pixel pack buffer at offset
/// `out` (no alignment rule: they are bytes). The blocks it was given
/// come back as they were; a level not given so is encoded (`compress`).
/// GL_INVALID_OPERATION for a level that is not compressed or has no
/// image.
pub(in crate::win32::opengl) fn get_compressed_tex_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, target: u32, level: i32, out: impl Into<u64>) {
    let out: u64 = out.into();
    let blocks = with_current(ctx, thread, |c, _| {
        let face = target.wrapping_sub(super::super::textures::GL_TEXTURE_CUBE_MAP_POSITIVE_X);
        // GL_TEXTURE_1D, 2D, 3D, RECTANGLE, 1D_ARRAY, 2D_ARRAY, a cube map face.
        if !matches!(target, 0x0DE0 | 0x0DE1 | 0x806F | 0x84F5 | 0x8C18 | 0x8C1A) && face >= 6 {
            c.set_error(gl::GL_INVALID_ENUM);
            return None;
        }
        let Ok(level) = u32::try_from(level) else {
            c.set_error(gl::GL_INVALID_VALUE);
            return None;
        };
        let name = c.bound_to(super::super::textures::binding_target(target));
        let texture = c.textures.get(&name);
        let internal = texture.and_then(|t| t.level_image(level as usize)).map(|i| i.internal).filter(|&i| super::super::proxy::compressed_block_bytes(i).is_some());
        let (Some(t), Some(internal)) = (texture, internal) else {
            c.set_error(gl::GL_INVALID_OPERATION);
            return None;
        };
        let layers: Vec<u32> = if face < 6 { vec![face] } else { (0..t.layers_of(level as usize)).collect() };
        let mut data = Vec::new();
        for layer in layers {
            data.extend(t.layer_blocks(level, layer, internal)?);
        }
        let buffer = pixel_buffer(c, false);
        if buffer != 0 {
            if let Err(error) = check_pixel_buffer(c, buffer, out, data.len(), None) {
                c.set_error(error);
                return None;
            }
        }
        Some((buffer, data))
    })
    .flatten();
    let Some((buffer, data)) = blocks else { return };
    write_packed(ctx, memory, thread, out, buffer, data.len(), |bytes| bytes.copy_from_slice(&data));
}

/// Whether integer internal format `internal` is a signed one (GL_R8I,
/// GL_RGBA32I...; the unsigned ones are GL_..UI).
fn signed_integer_format(internal: u32) -> bool {
    matches!(internal, 0x8D82..=0x8D8F) || ((0x8231..=0x823C).contains(&internal) && internal % 2 == 1)
}

/// glGetTexImage (OpenGL 2.1 section 6.1.4): level `level` of the
/// texture bound to `target` (a cube map's face by its own), its whole
/// image with its border, its texels assigned to R, G, B and A as table
/// 6.1 says (a luminance texture's L in R) and packed like glReadPixels'
/// pixels, without the pixel transfer; a 3D image's slices (an array's
/// layers) with GL_PACK_IMAGE_HEIGHT and GL_PACK_SKIP_IMAGES too; a
/// depth-stencil texture's depth and stencil as GL_DEPTH_STENCIL (GL 3.0);
/// into client memory or the pixel pack buffer.
pub(super) fn get_tex_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32, a: &Args) {
    use super::super::packing::{self, Pack, Value};
    use super::super::textures::{is_float_format, is_integer_format, Kind};
    let (target, level, format, kind, out) = (a.u(0), a.i(1), a.u(2), a.u(3), a.p(4));
    let image = with_current(ctx, thread, |c, client| {
        let face = target.wrapping_sub(super::super::textures::GL_TEXTURE_CUBE_MAP_POSITIVE_X);
        // GL_TEXTURE_1D, 2D, 3D, RECTANGLE, 1D_ARRAY, 2D_ARRAY, a cube map face.
        if !matches!(target, 0x0DE0 | 0x0DE1 | 0x806F | 0x84F5 | 0x8C18 | 0x8C1A) && face >= 6 {
            c.set_error(gl::GL_INVALID_ENUM);
            return None;
        }
        let Ok(level) = usize::try_from(level) else {
            c.set_error(gl::GL_INVALID_VALUE);
            return None;
        };
        if let Err(error) = packing::check(format, kind) {
            c.set_error(error);
            return None;
        }
        let (plain, integer) = packing::plain(format);
        if matches!(plain, packing::GL_COLOR_INDEX | packing::GL_STENCIL_INDEX) {
            c.set_error(gl::GL_INVALID_ENUM);
            return None;
        }
        let name = c.bound_to(super::super::textures::binding_target(target));
        // A level it has no image of: nothing written.
        let internal = c.textures.get(&name)?.level_image(level)?.internal;
        let depth = packing::is_depth(internal);
        let has_stencil = super::super::proxy::component_sizes(internal)[7] > 0;
        let integer_texture = is_integer_format(internal);
        // A colour format of a depth texture or the other way round, an
        // integer format of a texture that is not one or the other way
        // round; GL_DEPTH_STENCIL of a texture without stencil (GL 3.0
        // section 6.1.4).
        let depth_format = matches!(plain, packing::GL_DEPTH_COMPONENT | packing::GL_DEPTH_STENCIL);
        if depth != depth_format || integer != integer_texture || (plain == packing::GL_DEPTH_STENCIL && !has_stencil) {
            c.set_error(gl::GL_INVALID_OPERATION);
            return None;
        }
        let t = c.textures.get(&name)?;
        let ([w, h, d], texels) = t.image_with_border(level, (face < 6).then_some(face));
        let three_d = matches!(t.kind(), Kind::D3 | Kind::Array2);
        let span = Pack { store: &client.pack, size: [w, h, d], format, kind, three_d }.span();
        let buffer = match pack_buffer(c, out, span, kind) {
            Ok(buffer) => buffer,
            Err(error) => {
                c.set_error(error);
                return None;
            }
        };
        if plain == packing::GL_DEPTH_STENCIL {
            // The stencil kept with the level (zero where none was given
            // or around a border).
            let n = (w * h * d) as usize;
            let plane = n.max(1);
            let stencil: Vec<u8> = match t.stencil_of(level) {
                Some(s) if t.border_of(level) == 0 && face < 6 => s.get(face as usize * plane..(face as usize + 1) * plane).map(<[u8]>::to_vec).unwrap_or_default(),
                Some(s) if t.border_of(level) == 0 => s.to_vec(),
                _ => Vec::new(),
            };
            let pairs = texels.iter().enumerate().map(|(i, t)| (t[0], i64::from(stencil.get(i).copied().unwrap_or(0)))).collect();
            return Some(([w, h, d], ReadValues::DepthStencil(pairs), true, three_d, client.pack, buffer, span));
        }
        let one = if integer_texture { f32::from_bits(1) } else { 1.0 };
        let signed = signed_integer_format(internal);
        let groups: Vec<[Value; 4]> = texels
            .into_iter()
            .map(|texel| {
                let rgba = if depth { texel } else { packing::texture_rgba(internal, texel, one) };
                // L is R here (table 6.1 put a luminance texture's L in R).
                let (values, _) = packing::select(format, rgba, false);
                values.map(|v| match (integer_texture, signed) {
                    (true, true) => Value::Int(i64::from(v.to_bits() as i32)),
                    (true, false) => Value::Int(i64::from(v.to_bits())),
                    _ => Value::Norm(v),
                })
            })
            .collect();
        // A float texture's values are not clamped to [0, 1]: as floats
        // they stay as they are, as a normalized type they clamp to its
        // range ([-1, 1] for a signed one).
        let clamp = !is_float_format(internal);
        Some(([w, h, d], ReadValues::Colors(groups), clamp, three_d, client.pack, buffer, span))
    })
    .flatten();
    let Some((size, values, clamp, three_d, store, buffer, span)) = image else { return };
    let pack = Pack { store: &store, size, format, kind, three_d };
    write_packed(ctx, memory, thread, out, buffer, span, |bytes| match values {
        ReadValues::Colors(groups) => pack.colors(bytes, groups.into_iter(), clamp),
        ReadValues::Indices(indices) => pack.indices(bytes, indices.into_iter()),
        ReadValues::DepthStencil(pairs) => pack.depth_stencil(bytes, pairs.into_iter()),
    });
}

/// Whether the bound 2D texture keeps float texels (its sub-images go
/// through `tex_upload`).
pub(super) fn bound_keeps_floats(ctx: &ApiContext, thread: u32) -> bool {
    with_current(ctx, thread, |c, _| c.textures.get(&c.bound_texture).is_some_and(|t| t.floats.is_some())).unwrap_or(false)
}

/// A texture upload of any target and format (`textures::TexUpload`):
/// `size` texels (width, height, depth) of `format` and `kind` at
/// `pixels` under the unpack modes (a 3D or array image's with
/// GL_UNPACK_IMAGE_HEIGHT and GL_UNPACK_SKIP_IMAGES), bottom row first,
/// layers after each other; or the error it is (`Cmd::Error`).
#[allow(clippy::too_many_arguments)]
pub(in crate::win32::opengl) fn tex_upload(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    thread: u32,
    target: u32,
    level: u32,
    internal: u32,
    size: [u32; 3],
    offset: Option<[i32; 3]>,
    format: u32,
    kind: u32,
    pixels: impl Into<u64>,
) -> Cmd {
    use super::super::packing::{self, Unpack};
    let [width, height, depth] = size;
    let size = [width, height, depth.max(1)];
    let (store, internal) = with_current(ctx, thread, |c, client| {
        // A sub-image is in the texture's own format.
        let internal = if offset.is_some() { c.textures.get(&c.bound_to(target)).map_or(internal, |t| t.internal) } else { internal };
        (client.unpack, internal)
    })
    .unwrap_or((packing::PixelStore::default(), internal));
    // GL 3.0 section 3.8.1: depth (or depth and stencil) data for a
    // depth texture, and only for one.
    let depth_data = matches!(packing::plain(format).0, packing::GL_DEPTH_COMPONENT | packing::GL_DEPTH_STENCIL);
    let depth_texture = packing::is_depth(internal);
    let known = super::super::proxy::component_sizes(internal).iter().any(|&b| b > 0);
    if known && depth_data != depth_texture {
        return Cmd::Error(gl::GL_INVALID_OPERATION);
    }
    // GL_TEXTURE_3D and GL_TEXTURE_2D_ARRAY (and their proxies): the
    // image modes count.
    let three_d = matches!(target, 0x806F | 0x8070 | 0x8C1A | 0x8C1B);
    // (A float or depth level keeps four floats a texel beside the texels.)
    let wide = if depth_texture || super::super::textures::is_float_format(internal) || super::super::textures::is_integer_format(internal) { 5 } else { 1 };
    if too_many_texels(size) || !texels_available(size.iter().map(|&v| v.max(1) as usize).product::<usize>().saturating_mul(wide)) {
        return Cmd::Error(gl::GL_OUT_OF_MEMORY);
    }
    let unpack = Unpack { store: &store, size, format, kind, three_d };
    let bytes = match unpack_bytes(ctx, memory, thread, &unpack, pixels) {
        Ok(bytes) => bytes,
        Err(error) => return Cmd::Error(error),
    };
    let texels = texels_of(bytes.as_deref(), &unpack, internal);
    let integer = super::super::textures::is_integer_format(internal);
    let raw = bytes.as_deref().unwrap_or(&[]);
    let layout = unpack.layout();
    let mut stencil = None;
    let floats = if depth_texture {
        // Depth at full precision, as grey (what sampling it without a
        // comparison gives), clamped to [0, 1]; GL_DEPTH_STENCIL data's
        // stencil kept beside it.
        let depths: Vec<f32> = if bytes.is_none() {
            // No data: as far as the texels (white), depth 1.
            vec![1.0; texels.len()]
        } else if packing::is_depth_stencil_type(kind) {
            let groups = unpack.depth_stencil(raw);
            stencil = Some(groups.iter().map(|g| g.1).collect::<Vec<u8>>());
            groups.into_iter().map(|g| g.0).collect()
        } else {
            super::super::textures::decode_floats(raw, &layout, size, format, kind, false).into_iter().map(|f| f[0]).collect()
        };
        Some(depths.into_iter().map(|d| if d.is_nan() { 0.0 } else { d.clamp(0.0, 1.0) }).map(|d| [d, d, d, 1.0]).collect())
    } else if super::super::textures::is_float_format(internal) || integer {
        Some(super::super::textures::decode_floats(raw, &layout, size, format, kind, integer))
    } else {
        None
    };
    if frames::trace() {
        frames::uploaded(&texels);
    }
    Cmd::TexUpload(Box::new(super::super::textures::TexUpload { target, level, internal, size, offset, texels, floats, border: 0, stencil }))
}

/// A whole image's upload (`tex_upload`) with a border of `border`.
pub(in crate::win32::opengl) fn with_border(mut cmd: Cmd, border: u32) -> Cmd {
    if let Cmd::TexUpload(up) = &mut cmd {
        up.border = border;
    }
    cmd
}
