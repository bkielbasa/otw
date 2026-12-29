//! IDXGIOutputDuplication (#2754): the desktop's picture as a texture of
//! the program's device, frame by frame. The frames are
//! `gdi::duplicate`'s; what each call answers is what Windows Server 2025
//! and 2022 without a GPU answered (`dda2754`, x64 and x86).
//!
//! Where OTW is not as that machine:
//!
//! - It has no hardware pointer there, so the pointer is in the picture
//!   and never told of. OTW's desktop draws its pointer over the picture:
//!   it is told of beside it, as the documentation says of a hardware
//!   pointer (its place and image, a frame of its own when only it moved).
//! - The refresh rate is OTW's 60 Hz, not that driver's -2/-2.
//! - A texture kept past ReleaseFrame keeps its picture until the next
//!   frame, where Windows gives zeros.

#[allow(unused_imports)]
use crate::platform as std;

use super::dxgi::put_words;
use super::*;
use crate::win32::gdi::duplicate::{self, Duplicate, Frame, Look, PointerShape, Refused};
use crate::win32::gfx::Rect;
use crate::win32::sync::{self, limits, Nap};
use std::sync::Mutex;

const E_ACCESSDENIED: u64 = 0x8007_0005;
const DXGI_ERROR_MORE_DATA: u64 = 0x887A_0003;
const DXGI_ERROR_NOT_CURRENTLY_AVAILABLE: u64 = 0x887A_0022;
const DXGI_ERROR_ACCESS_LOST: u64 = 0x887A_0026;
const DXGI_ERROR_WAIT_TIMEOUT: u64 = 0x887A_0027;

/// The frame's texture: D3D11_RESOURCE_MISC_RESTRICT_SHARED_RESOURCE,
/// SHARED_NTHANDLE and SHARED_KEYEDMUTEX.
const TEXTURE_MISC: u32 = 0x2900;

/// The call `sync::limits` knows AcquireNextFrame's wait by.
const ACQUIRE: &str = "AcquireNextFrame";

/// A duplication of the output.
#[derive(Clone, Debug)]
pub(super) struct Duplication {
    device: u32,
    /// The texture object each frame's picture is put into.
    texture: u32,
    shown: Arc<Mutex<Duplicate>>,
    /// The frame the program has now.
    frame: Option<Held>,
    /// Where MapDesktopSurface put the picture, in the program's heap.
    mapped: Option<u32>,
}

/// A frame between AcquireNextFrame and ReleaseFrame.
#[derive(Clone, Debug)]
struct Held {
    dirty: Vec<Rect>,
    shape: Option<Arc<PointerShape>>,
    /// ReleaseFrame said that the duplication is lost. It is not released
    /// all the same (measured): no other frame comes.
    told_lost: bool,
}

impl Duplication {
    /// What goes with it: the objects it holds, and its memory.
    pub(super) fn leftovers(&self) -> ([u32; 2], Option<u32>) {
        ([self.texture, self.device], self.mapped)
    }

    fn lost(&self, ctx: &ApiContext) -> bool {
        self.shown.lock().unwrap_or_else(|p| p.into_inner()).lost(ctx)
    }
}

/// Whether DuplicateOutput1 gives a picture for this format (it is BGRA
/// whichever of them a program names: the desktop's own format).
fn duplicated(format: u32) -> bool {
    matches!(
        format,
        format::B8G8R8A8_UNORM | format::B8G8R8A8_UNORM_SRGB | format::R8G8B8A8_UNORM | format::R8G8B8A8_UNORM_SRGB | format::R16G16B16A16_FLOAT | format::R10G10B10A2_UNORM
            | 89 // R10G10B10_XR_BIAS_A2_UNORM
    )
}

/// IDXGIOutput1::DuplicateOutput (device, &duplication) and
/// IDXGIOutput5::DuplicateOutput1 (device, flags, format count, formats,
/// &duplication).
pub(super) fn duplicate_output(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> u64 {
    // Pointers whole (#2028).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let by_format = method == "DuplicateOutput1";
    let out = w(if by_format { 5 } else { 2 });
    if w(1) == 0 || out == 0 {
        return E_INVALIDARG;
    }
    put_ptr_at(memory, out, 0);
    if by_format {
        // Only for a thread aware of each monitor's DPI (either version).
        let context = crate::win32::dpi::thread_context(&ctx.shared.borrow(), memory.current_thread());
        if crate::win32::dpi::awareness_of(context) != 2 {
            return DXGI_ERROR_UNSUPPORTED;
        }
        let (count, formats) = (w(3) as u32, w(4));
        let named = formats != 0 && (0..count.min(1024)).any(|i| memory.read_u32_at(formats + 4 * u64::from(i)).is_some_and(duplicated));
        if !named {
            return E_INVALIDARG;
        }
    }
    let of = u32::try_from(w(1)).ok().and_then(|va| match object(ctx, va)? {
        Object::Device { .. } | Object::DxgiDevice { .. } => device_of(ctx, va),
        _ => None,
    });
    let Some(device) = of else { return E_NOINTERFACE };
    // The output is the display adapter's, not the software one's.
    if device_adapter(ctx, device) != 0 {
        return E_INVALIDARG;
    }
    // One for each process and output, but for those that lost the screen.
    let others: Vec<Duplication> = {
        let shared = ctx.shared.borrow();
        let objects = &shared.ext.get::<State>().objects;
        objects.values().filter_map(|(o, _)| if let Object::Duplication(d) = o { Some(d.clone()) } else { None }).collect()
    };
    if others.iter().any(|d| !d.lost(ctx)) {
        return E_INVALIDARG;
    }
    drop(others);
    let shown = match Duplicate::new(ctx) {
        Ok(shown) => shown,
        Err(Refused::Secure) => return E_ACCESSDENIED,
        Err(Refused::TooMany) => return DXGI_ERROR_NOT_CURRENTLY_AVAILABLE,
    };
    let texture = making(ctx, Some(device), || picture_texture(ctx, memory, shown.size()));
    add_ref(ctx, device);
    let made = Duplication { device, texture, shown: Arc::new(Mutex::new(shown)), frame: None, mapped: None };
    let made = new_object(ctx, memory, Object::Duplication(made));
    put_ptr_at(memory, out, made);
    S_OK
}

/// The texture the frames are put into.
fn picture_texture(ctx: &ApiContext, memory: &mut dyn GuestMemory, (width, height): (u32, u32)) -> u32 {
    const BIND: u32 = 0x20 | 0x8; // RENDER_TARGET | SHADER_RESOURCE
    let id = new_resource(ctx, Resource {
        data: Data::Texture(Texture::new(format::B8G8R8A8_UNORM, width, height, 1, 1, 1)),
        dimension: 3,
        usage: 0,
        bind: BIND,
        cpu_access: 0,
        misc: TEXTURE_MISC,
        stride: 0,
        samples: 1,
        filled: 0,
        counter: 0,
    });
    let desc = [width, height, 1, 1, format::B8G8R8A8_UNORM, 1, 0, 0, BIND, 0, TEXTURE_MISC];
    let desc = desc.iter().flat_map(|v| v.to_le_bytes()).collect();
    new_object(ctx, memory, Object::Resource { kind: Kind::Texture2D, id, desc })
}

fn found(ctx: &ApiContext, this: u32) -> Option<Duplication> {
    match object(ctx, this)? {
        Object::Duplication(d) => Some(d),
        _ => None,
    }
}

fn change(ctx: &ApiContext, this: u32, f: impl FnOnce(&mut Duplication)) {
    if let Some((Object::Duplication(d), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
        f(d);
    }
}

/// The picture of texture object `texture`, for `f` to change.
fn with_picture<R>(ctx: &ApiContext, texture: u32, f: impl FnOnce(&mut Vec<u8>) -> R) -> Option<R> {
    let id = resource_id(ctx, texture)?;
    // (Out of the process's state meanwhile, which `f` looks at; the lock
    // is held.)
    let mut picture = {
        let mut shared = ctx.shared.borrow_mut();
        match &mut shared.ext.get_mut::<State>().resources.get_mut(&id)?.data {
            Data::Texture(t) => core::mem::take(t.data.first_mut()?),
            _ => return None,
        }
    };
    let result = f(&mut picture);
    let mut shared = ctx.shared.borrow_mut();
    if let Some(Data::Texture(t)) = shared.ext.get_mut::<State>().resources.get_mut(&id).map(|r| &mut r.data) {
        if let Some(data) = t.data.first_mut() {
            *data = picture;
        }
    }
    Some(result)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    // Pointers whole (#2028).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let Some(duplication) = found(ctx, this) else { return E_INVALIDARG };
    match method {
        // (iid, &parent): the output.
        "GetParent" => {
            let output = singleton(ctx, memory, Kind::Output);
            query_at(ctx, memory, output, w(1), w(2))
        }
        "GetDesc" => {
            // DXGI_MODE_DESC (a progressive 60 Hz one), the rotation
            // (identity) and whether the picture is in system memory
            // (MapDesktopSurface works).
            let (width, height) = duplication.shown.lock().unwrap_or_else(|p| p.into_inner()).size();
            if w(1) != 0 {
                put_words(memory, w(1), &[width, height, 60, 1, format::B8G8R8A8_UNORM, 1, 0, 1, 1]);
            }
            S_OK
        }
        "AcquireNextFrame" => acquire(ctx, memory, this, a),
        "ReleaseFrame" => match &duplication.frame {
            Some(held) if !held.told_lost => {
                if duplication.lost(ctx) {
                    change(ctx, this, |d| d.frame.iter_mut().for_each(|held| held.told_lost = true));
                    return DXGI_ERROR_ACCESS_LOST;
                }
                change(ctx, this, |d| d.frame = None);
                S_OK
            }
            _ => DXGI_ERROR_INVALID_CALL,
        },
        // (buffer size, buffer, &size needed)
        "GetFrameDirtyRects" | "GetFrameMoveRects" => {
            let (size, buffer, need) = (w(1) as u32, w(2), w(3));
            if size == 0 || buffer == 0 || need == 0 {
                return E_INVALIDARG;
            }
            let held = match frame_of(ctx, memory, &duplication, need) {
                Ok(held) => held,
                Err(hr) => return hr,
            };
            // (Nothing is told as moved, only as drawn again, as there.)
            let rects: &[Rect] = if method == "GetFrameDirtyRects" { &held.dirty } else { &[] };
            put_words(memory, need, &[16 * rects.len() as u32]);
            if size < 16 * rects.len() as u32 {
                return DXGI_ERROR_MORE_DATA;
            }
            for (i, r) in rects.iter().enumerate() {
                put_words(memory, buffer + 16 * i as u64, &[r.left as u32, r.top as u32, r.right as u32, r.bottom as u32]);
            }
            S_OK
        }
        // (buffer size, buffer, &size needed, &DXGI_OUTDUPL_POINTER_SHAPE_INFO)
        "GetFramePointerShape" => {
            let (size, buffer, need, info) = (w(1) as u32, w(2), w(3), w(4));
            if size == 0 || buffer == 0 || need == 0 || info == 0 {
                return E_INVALIDARG;
            }
            let held = match frame_of(ctx, memory, &duplication, need) {
                Ok(held) => held,
                Err(hr) => return hr,
            };
            // The same image as before: nothing, and no error.
            let Some(shape) = &held.shape else {
                put_words(memory, need, &[0]);
                put_words(memory, info, &[0; 6]);
                return S_OK;
            };
            put_words(memory, need, &[shape.pixels.len() as u32]);
            if (size as usize) < shape.pixels.len() {
                return DXGI_ERROR_MORE_DATA;
            }
            let _ = memory.write_bytes_at(buffer, &shape.pixels);
            put_words(memory, info, &[shape.kind, shape.width, shape.height, 4 * shape.width, shape.hot.0 as u32, shape.hot.1 as u32]);
            S_OK
        }
        // (&DXGI_MAPPED_RECT: the pitch, then the pointer)
        "MapDesktopSurface" => {
            if w(1) == 0 {
                return E_INVALIDARG;
            }
            if duplication.frame.is_none() || duplication.mapped.is_some() {
                return DXGI_ERROR_INVALID_CALL;
            }
            let (width, _) = duplication.shown.lock().unwrap_or_else(|p| p.into_inner()).size();
            let picture = with_picture(ctx, duplication.texture, |picture| picture.clone()).unwrap_or_default();
            let Some(at) = ctx.shared.borrow_mut().heap.alloc(picture.len().max(1) as u32) else { return E_OUTOFMEMORY };
            let _ = memory.write_bytes(at, &picture);
            put_words(memory, w(1), &[4 * width]);
            let pointer = w(1) + u64::from(ptr(memory));
            put_ptr_at(memory, pointer, at);
            change(ctx, this, |d| d.mapped = Some(at));
            S_OK
        }
        "UnMapDesktopSurface" => {
            let Some(at) = duplication.mapped else { return DXGI_ERROR_INVALID_CALL };
            change(ctx, this, |d| d.mapped = None);
            ctx.shared.borrow_mut().heap.free(at);
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

/// The frame the program has; an error without one, and one of a lost
/// screen (then the size at `need` is 0).
fn frame_of<'a>(ctx: &ApiContext, memory: &mut dyn GuestMemory, duplication: &'a Duplication, need: u64) -> Result<&'a Held, u64> {
    let held = duplication.frame.as_ref().ok_or(DXGI_ERROR_INVALID_CALL)?;
    if duplication.lost(ctx) {
        put_words(memory, need, &[0]);
        return Err(DXGI_ERROR_ACCESS_LOST);
    }
    Ok(held)
}

/// AcquireNextFrame (milliseconds, &DXGI_OUTDUPL_FRAME_INFO,
/// &IDXGIResource): the thread sleeps until the picture or the pointer
/// changed.
fn acquire(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, a: &[u64]) -> u64 {
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let (timeout, info, resource) = (w(1) as u32, w(2), w(3));
    if info == 0 || resource == 0 {
        return E_INVALIDARG;
    }
    let args = [w(0), w(1), info, resource];
    limits::limited(ctx, memory, ACQUIRE, &args, |_| timeout, |memory, limit| {
        // (Made again: a wait of its own for what is left of the time, as
        // it counts from the look before it.)
        if limit.again() {
            limit.go_on();
        }
        wait_for_frame(ctx, memory, this, limit, info, resource)
    })
}

fn wait_for_frame(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, limit: &mut limits::Limit, info: u64, resource: u64) -> u64 {
    loop {
        // (Another thread's draw has the pictures out meanwhile.)
        let thread = memory.current_thread();
        wait_for_draw(ctx, thread, ACQUIRE);
        // (Looked up at each turn: another thread may have taken a frame,
        // or released the duplication, while this one slept.)
        let Some(duplication) = found(ctx, this) else { return DXGI_ERROR_INVALID_CALL };
        if duplication.frame.is_some() {
            return DXGI_ERROR_INVALID_CALL;
        }
        let seen = duplicate::moment();
        let look = with_picture(ctx, duplication.texture, |picture| duplication.shown.lock().unwrap_or_else(|p| p.into_inner()).look(ctx, picture));
        match look {
            Some(Look::Frame(frame)) => return give(ctx, memory, this, &duplication, frame, info, resource),
            Some(Look::Nothing) => {}
            Some(Look::Lost) | None => return DXGI_ERROR_ACCESS_LOST,
        }
        if limit.over() || sync::ending(ctx, memory) {
            return DXGI_ERROR_WAIT_TIMEOUT;
        }
        // Until something changes; what the program drew already shows at
        // the next vertical blank (the headless runner's).
        drop(duplication);
        let nap = match duplicate::due_in(ctx) {
            Some(ms) if ms < limit.ms() => sync::nap_for_screen(ctx, memory, duplicate::moment(), ms),
            _ => sync::nap_for_screen(ctx, memory, seen, limit.ms()),
        };
        if nap == Nap::OffCpu {
            // (The call is made again; what this one answers is not read.)
            return DXGI_ERROR_WAIT_TIMEOUT;
        }
        limit.go_on();
    }
}

/// Hand `frame` to the program: its DXGI_OUTDUPL_FRAME_INFO and texture.
fn give(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, duplication: &Duplication, frame: Frame, info: u64, resource: u64) -> u64 {
    let shape = frame.shape.map(Arc::new);
    // (The performance counter's microseconds.)
    let _ = memory.write_u64_at(info, frame.shown_at);
    let _ = memory.write_u64_at(info + 8, frame.pointer_at);
    let (x, y) = frame.pointer.unwrap_or_default();
    let fields = [
        frame.frames,
        u32::from(frame.coalesced),
        u32::from(frame.masked),
        x as u32,
        y as u32,
        u32::from(frame.pointer.is_some()),
        16 * frame.dirty.len() as u32,
        shape.as_ref().map_or(0, |s| s.pixels.len() as u32),
    ];
    put_words(memory, info + 16, &fields);
    change(ctx, this, |d| d.frame = Some(Held { dirty: frame.dirty, shape, told_lost: false }));
    // (Its IDXGIResource side holds the texture.)
    add_ref(ctx, duplication.texture);
    let side = making(ctx, Some(duplication.device), || new_object(ctx, memory, Object::DxgiResource { resource: duplication.texture }));
    put_ptr_at(memory, resource, side);
    S_OK
}

#[cfg(test)]
#[path = "duplication/tests.rs"]
mod tests;
