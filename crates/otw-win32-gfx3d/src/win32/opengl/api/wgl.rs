//! WGL: the pixel formats, contexts made and made current per thread, font bitmaps and frames shown in their windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const PFD_DOUBLEBUFFER: u32 = 0x1;
const PFD_DRAW_TO_WINDOW: u32 = 0x4;
const PFD_SUPPORT_GDI: u32 = 0x10;
const PFD_SUPPORT_OPENGL: u32 = 0x20;
const PFD_DOUBLEBUFFER_DONTCARE: u32 = 0x4000_0000;

/// The pixel formats: 1 double-buffered, 2 single-buffered, 3 and 4
/// double-buffered with 4 and 2 samples a pixel (WGL_SAMPLES_ARB); all
/// 32-bit RGBA with a 24-bit depth and an 8-bit stencil buffer.
const FORMATS: u32 = 4;

/// A pixel format's samples a pixel (1: not a multisample one).
pub(in crate::win32::opengl) fn format_samples(format: u32) -> u32 {
    match format {
        3 => 4,
        4 => 2,
        _ => 1,
    }
}

/// wglChoosePixelFormatARB's formats for a request: double-buffered
/// unless WGL_DOUBLE_BUFFER_ARB is false, with at least
/// WGL_SAMPLE_BUFFERS_ARB sample buffers and WGL_SAMPLES_ARB samples
/// (both minimums), the fewest samples first.
pub(in crate::win32::opengl) fn choose_formats(double: bool, sample_buffers: u32, samples: u32) -> Vec<u32> {
    let mut formats: Vec<u32> = (1..=FORMATS)
        .filter(|&f| (f != 2) == double)
        .filter(|&f| {
            let n = format_samples(f);
            let buffers = u32::from(n > 1);
            buffers >= sample_buffers && (n > 1 && n >= samples || n == 1 && samples <= 1)
        })
        .collect();
    formats.sort_by_key(|&f| format_samples(f));
    formats
}

fn describe(format: u32) -> [u8; 40] {
    let mut d = [0u8; 40];
    d[0..2].copy_from_slice(&40u16.to_le_bytes());
    d[2..4].copy_from_slice(&1u16.to_le_bytes());
    let flags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | if format != 2 { PFD_DOUBLEBUFFER } else { PFD_SUPPORT_GDI };
    d[4..8].copy_from_slice(&flags.to_le_bytes());
    d[8] = 0; // PFD_TYPE_RGBA
    d[9] = 32;
    // Red, green, blue bits and shifts; alpha.
    d[10..18].copy_from_slice(&[8, 16, 8, 8, 8, 0, 8, 24]);
    d[23] = 24;
    d[24] = 8;
    d
}

pub(super) fn window_size(ctx: &ApiContext, hdc: u32) -> Option<(u32, u32)> {
    let shared = ctx.shared.borrow();
    let hwnd = crate::win32::gdi::window_of_dc(&shared, hdc)?;
    let window = shared.gui.window(hwnd)?;
    let (w, h) = crate::win32::user::client_size(window);
    Some((w.max(0) as u32, h.max(0) as u32))
}

fn format_key(ctx: &ApiContext, hdc: u32) -> u32 {
    crate::win32::gdi::window_of_dc(&ctx.shared.borrow(), hdc).unwrap_or(hdc)
}

/// The WGL and pixel-format functions.
pub(super) fn wgl(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u64> {
    let thread = memory.current_thread();
    Some(match name {
        "ChoosePixelFormat" | "wglChoosePixelFormat" => {
            // (The descriptor, the attribute lists and the outs below
            // whole: #2226. A device context is a handle, a value.)
            let flags = memory.read_u32_at(a.p(1) + 4).unwrap_or(0);
            if flags & PFD_DOUBLEBUFFER != 0 || flags & PFD_DOUBLEBUFFER_DONTCARE != 0 {
                1
            } else {
                2
            }
        }
        "DescribePixelFormat" | "wglDescribePixelFormat" => {
            let (format, size, out) = (a.u(1), a.u(2), a.p(3));
            if out != 0 && (1..=FORMATS).contains(&format) {
                let d = describe(format);
                let _ = memory.write_bytes_at(out, &d[..(size as usize).min(40)]);
            }
            u64::from(FORMATS)
        }
        "GetPixelFormat" | "wglGetPixelFormat" => {
            let key = format_key(ctx, a.u(0));
            u64::from(ctx.shared.borrow().ext.get::<State>().formats.get(&key).copied().unwrap_or(0))
        }
        "SetPixelFormat" | "wglSetPixelFormat" => {
            let format = a.u(1);
            if !(1..=FORMATS).contains(&format) {
                ctx.shared.borrow_mut().last_error = 2000; // ERROR_INVALID_PIXEL_FORMAT
                return Some(0);
            }
            let key = format_key(ctx, a.u(0));
            let mut shared = ctx.shared.borrow_mut();
            // A window's format is set once.
            match shared.ext.get_mut::<State>().formats.get(&key) {
                Some(&set) if set != format => 0,
                _ => {
                    shared.ext.get_mut::<State>().formats.insert(key, format);
                    1
                }
            }
        }
        "wglCreateContextAttribsARB" => {
            // Attributes: WGL_CONTEXT_MAJOR/MINOR_VERSION_ARB,
            // WGL_CONTEXT_PROFILE_MASK_ARB (core 1, compatibility 2).
            let (hdc, attribs) = (a.u(0), a.p(2));
            let mut pairs = Vec::new();
            let mut at = attribs;
            while attribs != 0 && pairs.len() < 64 {
                let key = memory.read_u32_at(at).unwrap_or(0);
                if key == 0 {
                    break;
                }
                pairs.push((key, memory.read_u32_at(at + 4).unwrap_or(0)));
                at += 8;
            }
            let Some((version, core)) = context_version(&pairs) else {
                ctx.shared.borrow_mut().last_error = 0x2095; // ERROR_INVALID_VERSION_ARB
                return Some(0);
            };
            let handle = create_context(ctx, hdc);
            if handle != 0 {
                let mut shared = ctx.shared.borrow_mut();
                if a.p(1) != 0 {
                    shared.ext.get_mut::<State>().share(a.h(1), handle);
                }
                if let Some((c, _)) = shared.ext.get_mut::<State>().contexts.get_mut(&handle) {
                    c.version = version;
                    c.core = core;
                }
            }
            u64::from(handle)
        }
        "wglChoosePixelFormatARB" => {
            // By WGL_DOUBLE_BUFFER_ARB, WGL_SAMPLE_BUFFERS_ARB and
            // WGL_SAMPLES_ARB (`choose_formats`); the rest every format
            // has.
            let (attribs, max, out, count) = (a.p(1), a.u(3), a.p(4), a.p(5));
            let (mut double, mut sample_buffers, mut samples) = (true, 0, 0);
            let mut at = attribs;
            while attribs != 0 {
                let key = memory.read_u32_at(at).unwrap_or(0);
                if key == 0 {
                    break;
                }
                let value = memory.read_u32_at(at + 4).unwrap_or(0);
                match key {
                    0x2011 => double = value != 0,
                    0x2041 => sample_buffers = value,
                    0x2042 => samples = value,
                    _ => {}
                }
                at += 8;
            }
            let formats = choose_formats(double, sample_buffers, samples);
            if out != 0 {
                for (i, &f) in formats.iter().take(max as usize).enumerate() {
                    let _ = memory.write_u32_at(out + 4 * i as u64, f);
                }
            }
            if count != 0 {
                let _ = memory.write_u32_at(count, formats.len().min(max as usize) as u32);
            }
            1
        }
        "wglGetPixelFormatAttribivARB" | "wglGetPixelFormatAttribfvARB" => {
            let (format, n, keys, out) = (a.u(1), a.u(3), a.p(4), a.p(5));
            for i in 0..u64::from(n.min(256)) {
                let key = memory.read_u32_at(keys + 4 * i).unwrap_or(0);
                let value = pixel_format_attrib(format, key);
                let bits = if name.ends_with("fvARB") { (value as f32).to_bits() } else { value };
                let _ = memory.write_u32_at(out + 4 * i, bits);
            }
            1
        }
        "wglCreateContext" | "wglCreateLayerContext" => u64::from(create_context(ctx, a.u(0))),
        "wglDeleteContext" => {
            // (A context is a small number of OTW's own: a value above
            // 4 GiB is none, though its low half may be one, #2226.)
            let mut shared = ctx.shared.borrow_mut();
            shared.ext.get_mut::<State>().unshare(a.h(0));
            let removed = shared.ext.get_mut::<State>().contexts.remove(&a.h(0)).is_some();
            shared.ext.get_mut::<State>().current.retain(|_, (context, _)| *context != a.h(0));
            u64::from(removed)
        }
        "wglMakeCurrent" => {
            let (hdc, context) = (a.u(0), a.h(1));
            if context == 0 {
                ctx.shared.borrow_mut().ext.get_mut::<State>().current.remove(&thread);
                return Some(1);
            }
            let size = window_size(ctx, hdc);
            let mut shared = ctx.shared.borrow_mut();
            let Some((c, _)) = shared.ext.get_mut::<State>().contexts.get_mut(&context) else {
                shared.last_error = 2004; // ERROR_INVALID_HANDLE... ERROR_INVALID_OPERATION
                return Some(0);
            };
            if let Some((w, h)) = size {
                c.resize(w, h);
            }
            shared.ext.get_mut::<State>().current.insert(thread, (context, hdc));
            1
        }
        "wglGetCurrentContext" => u64::from(ctx.shared.borrow().ext.get::<State>().current.get(&thread).map_or(0, |c| c.0)),
        "wglGetCurrentDC" => u64::from(ctx.shared.borrow().ext.get::<State>().current.get(&thread).map_or(0, |c| c.1)),
        "wglShareLists" => u64::from(ctx.shared.borrow_mut().ext.get_mut::<State>().share(a.h(0), a.h(1))),
        "wglCopyContext" | "wglRealizeLayerPalette" => 1,
        "wglGetProcAddress" => {
            let text = String::from_utf8_lossy(&crate::kernel::memory::read_cstr_at(memory, a.p(0))).into_owned();
            let known = signature(&text).is_some() && (extension_function(&text) || text.starts_with("gl"));
            if trace() {
                eprintln!("[gl] wglGetProcAddress({text}): {known}");
            }
            if !known {
                return Some(0);
            }
            u64::from(crate::win32::kernel32::dynamic_thunk(ctx, "opengl32.dll", &text).unwrap_or(0))
        }
        "wglSwapIntervalEXT" => {
            with_current(ctx, thread, |_, client| client.swap_interval = a.u(0));
            1
        }
        "wglGetSwapIntervalEXT" => u64::from(with_current(ctx, thread, |_, client| client.swap_interval).unwrap_or(1)),
        "wglGetExtensionsStringARB" | "wglGetExtensionsStringEXT" => u64::from(string(ctx, memory, WGL_EXTENSIONS)),
        "SwapBuffers" | "wglSwapBuffers" | "wglSwapLayerBuffers" => u64::from(present(ctx, memory, a.u(0), thread)),
        "wglUseFontBitmapsA" | "wglUseFontBitmapsW" => u64::from(use_font_bitmaps(ctx, thread, a.u(0), a.u(1), a.u(2), a.u(3))),
        "wglUseFontOutlinesA" | "wglUseFontOutlinesW" => {
            // Display lists of nothing: the text is left out.
            0
        }
        "wglDescribeLayerPlane" | "wglGetLayerPaletteEntries" | "wglSetLayerPaletteEntries" => 0,
        _ => return None,
    })
}

/// wglUseFontBitmaps: display lists `base + i` drawing glyph `first + i`
/// of the DC's font with glBitmap.
fn use_font_bitmaps(ctx: &ApiContext, thread: u32, hdc: u32, first: u32, count: u32, base: u32) -> bool {
    let Some((font, _)) = crate::win32::ttfont::dc_font(ctx, hdc) else { return false };
    let mut bitmaps = Vec::new();
    for code in first..first.saturating_add(count.min(65536)) {
        bitmaps.push(glyph_bitmap(&font, code));
    }
    with_current(ctx, thread, |c, _| {
        for (i, bitmap) in bitmaps.into_iter().enumerate() {
            c.new_list(base + i as u32, false);
            c.command(Cmd::Bitmap(bitmap));
            c.end_list();
        }
    })
    .is_some()
}

/// A glyph as glBitmap draws it: GGO_BITMAP's rows (top first, DWORD
/// aligned) turned bottom first, placed by the glyph's origin.
pub(in crate::win32::opengl) fn glyph_bitmap(font: &crate::win32::ttfont::Font, code: u32) -> super::super::pixels::Bitmap {
    let metrics = font.glyph_metrics(font.glyph(code), None, true);
    let advance = (metrics.increment.0 as f32, metrics.increment.1 as f32);
    if metrics.empty {
        return super::super::pixels::Bitmap { width: 0, height: 0, origin: (0.0, 0.0), advance, bits: Vec::new() };
    }
    let (w, h) = metrics.black;
    let raw = metrics.bitmap(1); // GGO_BITMAP
    let pitch = w.div_ceil(32) * 4;
    let stride = w.div_ceil(8);
    let mut bits = Vec::with_capacity((stride * h) as usize);
    for row in (0..h).rev() {
        let at = (row * pitch) as usize;
        bits.extend((0..stride as usize).map(|i| raw.get(at + i).copied().unwrap_or(0)));
    }
    super::super::pixels::Bitmap {
        width: w,
        height: h,
        origin: (-metrics.origin.0 as f32, h as f32 - metrics.origin.1 as f32),
        advance,
        bits,
    }
}

/// The version and profile (core or not) of the context
/// wglCreateContextAttribsARB makes for its attributes (`(key, value)`
/// pairs: WGL_CONTEXT_MAJOR/MINOR_VERSION_ARB, WGL_CONTEXT_PROFILE_MASK_ARB
/// with core 1 and compatibility 2); `None` for a version OTW does not
/// have (above 3.3: ERROR_INVALID_VERSION_ARB).
///
/// Without a version the request is for 1.0, which the WGL_ARB_create_context
/// specification lets the driver answer with any version compatible with
/// it, the profile mask counting only from 3.2: desktop drivers give their
/// newest compatibility profile, and wgpu's OpenGL backend (wgpu 30, which
/// asks for a core profile with no version) needs at least 3.3 (#2010). So
/// a request without a version gets OTW's newest, 3.3, as a compatibility
/// profile; a 1.x or 2.x asked for by number still gets 2.1.
pub(super) fn context_version(attribs: &[(u32, u32)]) -> Option<((u32, u32), bool)> {
    let (mut major, mut minor, mut profile, mut numbered) = (1u32, 0u32, 1u32, false);
    for &(key, value) in attribs {
        match key {
            0x2091 => (major, numbered) = (value, true),
            0x2092 => minor = value,
            0x9126 => profile = value,
            _ => {}
        }
    }
    if (major, minor) > (3, 3) {
        return None;
    }
    Some(if !numbered {
        ((3, 3), false)
    } else if major >= 3 {
        ((3, 3), profile & 1 != 0 && (major, minor) >= (3, 2))
    } else {
        ((2, 1), false)
    })
}

/// A new context for `hdc`'s pixel format: its handle (0 without a
/// format).
fn create_context(ctx: &ApiContext, hdc: u32) -> u32 {
    let key = format_key(ctx, hdc);
    let format = ctx.shared.borrow().ext.get::<State>().formats.get(&key).copied();
    let Some(format) = format else {
        ctx.shared.borrow_mut().last_error = 2000;
        return 0;
    };
    let (w, h) = window_size(ctx, hdc).unwrap_or((1, 1));
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.next_context += 1;
    let handle = 0x0001_0000 + state.next_context;
    let client = Client {
        next_list: 1,
        next_texture: 1,
        single_buffered: format == 2,
        ..Client::default()
    };
    let mut context = Context::new(w, h);
    context.set_window_samples(format_samples(format));
    state.contexts.insert(handle, (context, client));
    handle
}

/// A WGL_ARB_pixel_format attribute of format 1 (double-buffered) or 2.
fn pixel_format_attrib(format: u32, key: u32) -> u32 {
    match key {
        0x2000 => FORMATS,                // WGL_NUMBER_PIXEL_FORMATS_ARB
        0x2001 | 0x2010 | 0x2003 => 1,    // DRAW_TO_WINDOW, SUPPORT_OPENGL, ACCELERATION below
        0x2011 => u32::from(format != 2), // WGL_DOUBLE_BUFFER_ARB
        0x2013 => 0x202B,                 // WGL_PIXEL_TYPE_ARB: TYPE_RGBA
        0x2014 => 32,                     // WGL_COLOR_BITS_ARB
        0x2015 | 0x2017 | 0x2019 | 0x201B => 8, // RED/GREEN/BLUE/ALPHA_BITS
        0x2016 => 16,                     // RED_SHIFT
        0x2018 => 8,                      // GREEN_SHIFT
        0x201A => 0,                      // BLUE_SHIFT
        0x201C => 24,                     // ALPHA_SHIFT
        0x2022 => 24,                     // WGL_DEPTH_BITS_ARB
        0x2023 => 8,                      // WGL_STENCIL_BITS_ARB
        0x2008 => 0x2027,                 // WGL_ACCELERATION_ARB: FULL
        0x2007 => 0x2028,                 // WGL_SWAP_METHOD_ARB: EXCHANGE
        0x2041 => u32::from(format_samples(format) > 1), // WGL_SAMPLE_BUFFERS_ARB
        0x2042 => format_samples(format) * u32::from(format_samples(format) > 1), // WGL_SAMPLES_ARB
        _ => 0,
    }
}

/// Show the current context's picture in the DC's window.
pub(super) fn present(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, thread: u32) -> bool {
    let size = window_size(ctx, hdc);
    // The framebuffer is lent to the window's DC, not copied (8 MB a
    // 1080p frame, #164): taken out of the context and put back. While
    // it is out (a big frame is copied without the process's lock, #214)
    // a draw or a swap of the context on another thread finds no
    // framebuffer, as while another thread draws (`Pass`).
    let (handle, width, height, color, lent) = {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<State>();
        // The context current on this thread, or else one current on
        // another thread for this DC.
        let handle = state.current.get(&thread).map(|c| c.0).or_else(|| state.current.values().find(|c| c.1 == hdc).map(|c| c.0));
        let Some(handle) = handle else { return false };
        let Some((context, _)) = state.contexts.get_mut(&handle) else { return false };
        // The picture the program asked for: a clear left pending done.
        context.replay_materialize();
        let Context { window_framebuffer, window_samples_kept, sample_buffers, width, height, color: own, .. } = context;
        let (width, height, color, samples) = match window_framebuffer {
            Some((w, h, color, _)) => (*w, *h, color, window_samples_kept),
            None => (*width, *height, own, sample_buffers),
        };
        // Another thread's draw has the framebuffer (`Pass`): nothing to
        // show yet.
        if color.len() != (width * height) as usize || color.is_empty() {
            return false;
        }
        // A multisample window shows its samples resolved (a copy).
        match samples.as_deref() {
            Some(samples) => (handle, width, height, super::super::framebuffer::resolve(color, samples), false),
            None => (handle, width, height, core::mem::take(color), true),
        }
    };
    // A big frame (a video's) is shown as the window's layer, copied
    // without the process's lock (#214); a smaller one into the surface.
    let drawn = crate::win32::gdi::present_layer(ctx, memory, hdc, width as i32, height as i32, &color)
        .unwrap_or_else(|| crate::win32::gdi::draw_frame(ctx, memory, hdc, width as i32, height as i32, &color));
    let mut shared = ctx.shared.borrow_mut();
    if let Some((context, _)) = shared.ext.get_mut::<State>().contexts.get_mut(&handle) {
        let slot = match &mut context.window_framebuffer {
            Some((w, h, slot, _)) if (*w, *h) == (width, height) => Some(slot),
            Some(_) => None,
            None if (context.width, context.height) == (width, height) => Some(&mut context.color),
            None => None,
        };
        if let Some(slot) = slot.filter(|s| lent && s.is_empty()) {
            *slot = color;
        }
        if let Some((w, h)) = size {
            context.resize(w, h);
        }
    }
    drawn
}

/// Call `f` with the thread's current context, if any.
/// For tests: `context` made current on `thread` (on no DC).
#[cfg(test)]
pub(in crate::win32::opengl) fn make_current(ctx: &ApiContext, thread: u32, context: Context) {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.next_context += 1;
    let handle = 0x0001_0000 + state.next_context;
    state.contexts.insert(handle, (context, Client::default()));
    state.current.insert(thread, (handle, 0));
}

pub(in crate::win32::opengl) fn with_current<R>(ctx: &ApiContext, thread: u32, f: impl FnOnce(&mut Context, &mut Client) -> R) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    let handle = state.current.get(&thread)?.0;
    state.share_into(handle);
    let (context, client) = state.contexts.get_mut(&handle)?;
    Some(f(context, client))
}

/// The DC the thread's context draws into.
pub(super) fn current_dc(ctx: &ApiContext, thread: u32) -> Option<u32> {
    ctx.shared.borrow().ext.get::<State>().current.get(&thread).map(|c| c.1)
}

#[cfg(test)]
mod tests;
