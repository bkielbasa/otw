//! DirectComposition (`dcomp.dll`) on OTW's Direct3D 11 (#206): the
//! device, its targets (a window each), visuals and rectangle clips. A
//! target's picture is its visual tree composed (`dcomp::compose`) when
//! the device commits and when a swap chain for composition presents, and
//! goes into the target's window like a swap chain's frame (`api::show`):
//! for Firefox's GPU process, a compositor window that shows in the
//! browser process's window (`embed`).
//!
//! Firefox's GPU process needs this device before it makes its
//! compositor window at all: without one, WebRender's ANGLE compositor
//! reports "RcANGLE(no compositor window)".

use super::super::dcomp::{self, Clip, Pixels, Rect, Visual};
use super::*;

/// DXGI_ALPHA_MODE_PREMULTIPLIED.
const ALPHA_PREMULTIPLIED: u32 = 1;
/// DXGI_ALPHA_MODE_IGNORE.
const ALPHA_IGNORE: u32 = 3;

/// BeginDraw on a surface already being drawn.
const DCOMPOSITION_ERROR_SURFACE_BEING_RENDERED: u64 = 0x8898_0801;
/// EndDraw (or SuspendDraw, ResumeDraw) on one that is not.
const DCOMPOSITION_ERROR_SURFACE_NOT_BEING_RENDERED: u64 = 0x8898_0802;

/// The largest virtual surface a side (DirectComposition's 2^24).
const VIRTUAL_LARGEST: u32 = 1 << 24;

/// An IDCompositionSurface or IDCompositionVirtualSurface (#235): its
/// pixels (premultiplied ARGB, kept between draws), the format and
/// alpha mode it was made with, the Direct3D device its update textures
/// belong to, and the draw in progress (the texture BeginDraw handed
/// out, and the rectangle it stands for).
#[derive(Clone, Debug)]
pub(super) struct Surface {
    pub virtual_: bool,
    format: u32,
    alpha: u32,
    rendering: u32,
    pixels: Pixels,
    drawing: Option<(u32, Rect)>,
    suspended: bool,
}

/// The formats a composition surface may have.
fn surface_format(format: u32) -> bool {
    matches!(format, format::B8G8R8A8_UNORM | format::R8G8B8A8_UNORM | format::R16G16B16A16_FLOAT)
}

/// DCompositionCreateDevice(2, 3)(rendering device, iid, &device). The
/// rendering device (an IDXGIDevice or ID3D11Device, or none) is not
/// needed: composition reads the swap chains' pictures on the CPU.
pub(super) fn create_device(ctx: &ApiContext, memory: &mut dyn GuestMemory, rendering: u32, iid: u32, out: u32) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    // Surfaces hand out textures of this device to draw in: ANGLE takes
    // only its own device's (EGL_D3D_TEXTURE_ANGLE).
    let rendering = if rendering == 0 { 0 } else { device_of(ctx, rendering).unwrap_or(0) };
    let va = new_object(ctx, memory, Object::DcompDevice { rendering });
    let hr = query(ctx, memory, va, iid, out);
    release(ctx, va);
    hr
}

/// What a visual or a target holds a reference to.
pub(super) fn held(object: &Object) -> Vec<u32> {
    match object {
        Object::DcompVisual(v) => {
            let mut held = v.children.clone();
            if v.content != 0 {
                held.push(v.content);
            }
            if let Clip::Object(clip) = v.clip {
                held.push(clip);
            }
            held
        }
        Object::DcompTarget { root, .. } if *root != 0 => vec![*root],
        Object::DcompSurface(Surface { drawing: Some((texture, _)), .. }) => vec![*texture],
        _ => Vec::new(),
    }
}

/// A float argument after `this`: in XMM1 on x64, S0 on ARM64, on the
/// stack for a 32-bit program.
fn float_arg(memory: &mut dyn GuestMemory, a: &[u64]) -> f32 {
    if memory.is_arm64() {
        f32::from_bits(memory.xmm(0) as u32)
    } else if ptr(memory) == 8 {
        f32::from_bits(memory.xmm(1) as u32)
    } else {
        f32::from_bits(a.get(1).copied().unwrap_or(0) as u32)
    }
}

fn floats(memory: &mut dyn GuestMemory, at: u32, n: usize) -> Vec<f32> {
    (0..n).map(|i| f32_at(memory, at + 4 * i as u32)).collect()
}

fn with_visual<R>(ctx: &ApiContext, va: u32, f: impl FnOnce(&mut Visual) -> R) -> Option<R> {
    match ctx.shared.borrow_mut().d3d11.objects.get_mut(&va) {
        Some((Object::DcompVisual(v), _)) => Some(f(v)),
        _ => None,
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    match kind {
        Kind::DcompDevice => device_call(ctx, memory, method, this, a),
        Kind::DcompTarget => match method {
            "SetRoot" => {
                let root = p(1);
                if root != 0 {
                    add_ref(ctx, root);
                }
                let old = match ctx.shared.borrow_mut().d3d11.objects.get_mut(&this) {
                    Some((Object::DcompTarget { root: r, .. }, _)) => std::mem::replace(r, root),
                    _ => 0,
                };
                if old != 0 {
                    release(ctx, old);
                }
                S_OK
            }
            _ => E_NOTIMPL,
        },
        Kind::DcompVisual => visual_call(ctx, memory, method, this, a),
        Kind::DcompSurface | Kind::DcompVirtualSurface => surface_call(ctx, memory, method, this, a),
        Kind::DcompClip => {
            let Some(index) = com::CLIP_SETTERS.iter().position(|(_, value)| *value == method) else {
                // The animated setters; the radii are not kept (corners
                // stay square).
                return S_OK;
            };
            if index < 4 {
                let value = float_arg(memory, a);
                if let Some((Object::DcompClip(r), _)) = ctx.shared.borrow_mut().d3d11.objects.get_mut(&this) {
                    r[index] = value;
                }
            }
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

fn device_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    match method {
        "Commit" => {
            let targets: Vec<u32> = ctx
                .shared
                .borrow()
                .d3d11
                .objects
                .iter()
                .filter(|(_, (o, _))| matches!(o, Object::DcompTarget { device, .. } if *device == this))
                .map(|(va, _)| *va)
                .collect();
            for target in targets {
                compose(ctx, memory, target);
            }
            S_OK
        }
        "WaitForCommitCompletion" => S_OK,
        // DCOMPOSITION_FRAME_STATISTICS: five 8-byte fields.
        "GetFrameStatistics" => {
            let _ = memory.write_bytes(p(1), &[0; 40]);
            S_OK
        }
        "CreateVisual" => {
            let va = new_object(ctx, memory, Object::DcompVisual(Visual::default()));
            put_ptr(memory, p(1), va);
            S_OK
        }
        "CreateRectangleClip" => {
            let va = new_object(ctx, memory, Object::DcompClip([f32::MIN, f32::MIN, f32::MAX, f32::MAX]));
            put_ptr(memory, p(1), va);
            S_OK
        }
        // (width, height, format, alpha mode, &surface)
        "CreateSurface" | "CreateVirtualSurface" => {
            let virtual_ = method == "CreateVirtualSurface";
            let (width, height, format, alpha, out) = (p(1), p(2), p(3), p(4), p(5));
            put_ptr(memory, out, 0);
            if out == 0 {
                return E_POINTER;
            }
            let largest = if virtual_ { VIRTUAL_LARGEST } else { 16384 };
            if !surface_format(format) || alpha > ALPHA_IGNORE || alpha == 2 || width > largest || height > largest {
                return E_INVALIDARG;
            }
            // A surface has pixels; a virtual one may start empty.
            if !virtual_ && (width == 0 || height == 0) {
                return E_INVALIDARG;
            }
            let rendering = match object(ctx, this) {
                Some(Object::DcompDevice { rendering }) => rendering,
                _ => 0,
            };
            let surface = Surface { virtual_, format, alpha, rendering, pixels: Pixels::new(width, height), drawing: None, suspended: false };
            let va = new_object(ctx, memory, Object::DcompSurface(surface));
            put_ptr(memory, out, va);
            S_OK
        }
        // (window, topmost, &target)
        "CreateTargetForHwnd" => {
            let va = new_object(ctx, memory, Object::DcompTarget { device: this, hwnd: p(1), root: 0 });
            put_ptr(memory, p(3), va);
            S_OK
        }
        _ => {
            // Transforms, effects and animations are not there.
            let out = match method {
                "CreateTransformGroup" | "CreateTransform3DGroup" => p(3),
                "CreateSurfaceFactory" | "CreateSurfaceFromHandle" | "CreateSurfaceFromHwnd" => p(2),
                _ => p(1),
            };
            put_ptr(memory, out, 0);
            E_NOTIMPL
        }
    }
}

fn visual_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    match method {
        "SetOffsetX" | "SetOffsetY" => {
            let value = float_arg(memory, a);
            with_visual(ctx, this, |v| if method == "SetOffsetX" { v.offset.0 = value } else { v.offset.1 = value });
            S_OK
        }
        // (const D2D_MATRIX_3X2_F&)
        "SetTransform" => {
            let m = floats(memory, p(1), 6);
            with_visual(ctx, this, |v| v.transform.copy_from_slice(&m));
            S_OK
        }
        // (IDCompositionTransform*): none of those is made; null resets.
        "SetTransformObject" => {
            if p(1) == 0 {
                with_visual(ctx, this, |v| v.transform = dcomp::IDENTITY);
            }
            S_OK
        }
        // (const D2D_RECT_F&)
        "SetClip" => {
            let r = floats(memory, p(1), 4);
            set_clip(ctx, this, Clip::Rect([r[0], r[1], r[2], r[3]]));
            S_OK
        }
        // (IDCompositionClip*): null removes the clip.
        "SetClipObject" => {
            let clip = p(1);
            if clip != 0 {
                add_ref(ctx, clip);
            }
            set_clip(ctx, this, if clip == 0 { Clip::None } else { Clip::Object(clip) });
            S_OK
        }
        // (IUnknown*): a swap chain for composition.
        "SetContent" => {
            let content = p(1);
            if content != 0 {
                add_ref(ctx, content);
            }
            let old = with_visual(ctx, this, |v| std::mem::replace(&mut v.content, content)).unwrap_or(0);
            if old != 0 {
                release(ctx, old);
            }
            S_OK
        }
        // (visual, insert above, reference visual)
        "AddVisual" => {
            let child = p(1);
            if child == 0 || child == this {
                return E_INVALIDARG;
            }
            let had = with_visual(ctx, this, |v| v.children.contains(&child)).unwrap_or(false);
            if !had {
                add_ref(ctx, child);
            }
            with_visual(ctx, this, |v| v.add(child, p(2) != 0, p(3)));
            S_OK
        }
        "RemoveVisual" => {
            let child = p(1);
            let had = with_visual(ctx, this, |v| {
                let before = v.children.len();
                v.children.retain(|&c| c != child);
                before != v.children.len()
            });
            if had == Some(true) {
                release(ctx, child);
                S_OK
            } else {
                E_INVALIDARG
            }
        }
        "RemoveAllVisuals" => {
            let children = with_visual(ctx, this, |v| std::mem::take(&mut v.children)).unwrap_or_default();
            for child in children {
                release(ctx, child);
            }
            S_OK
        }
        // Animations, effects, interpolation, border, composite, opacity
        // and back-face modes: the picture is the same without them.
        _ => S_OK,
    }
}

fn with_surface<R>(ctx: &ApiContext, va: u32, f: impl FnOnce(&mut Surface) -> R) -> Option<R> {
    match ctx.shared.borrow_mut().d3d11.objects.get_mut(&va) {
        Some((Object::DcompSurface(s), _)) => Some(f(s)),
        _ => None,
    }
}

/// A RECT at `at` as whole pixels; `whole` where there is none. None
/// for an empty one or one with a negative side.
fn rect_at(memory: &mut dyn GuestMemory, at: u32, whole: Rect) -> Option<Rect> {
    if at == 0 {
        return Some(whole);
    }
    let r: Vec<i32> = (0..4).map(|i| u32_at(memory, at + 4 * i) as i32).collect();
    if r.iter().any(|v| *v < 0) || r[2] <= r[0] || r[3] <= r[1] {
        return None;
    }
    Some([r[0] as u32, r[1] as u32, r[2] as u32, r[3] as u32])
}

/// `argb` (premultiplied ARGB words) into a 4-byte BGRA or RGBA texture.
fn fill_texture(texture: &mut Texture, argb: &[u32]) {
    let rgba = matches!(texture.format, format::R8G8B8A8_UNORM | format::R8G8B8A8_UNORM_SRGB);
    let bgra = matches!(texture.format, format::B8G8R8A8_UNORM | format::B8G8R8A8_UNORM_SRGB);
    let Some(data) = texture.data.first_mut() else { return };
    if !rgba && !bgra {
        return;
    }
    for (texel, &p) in data.chunks_exact_mut(4).zip(argb) {
        let b = p.to_le_bytes();
        texel.copy_from_slice(&if rgba { [b[2], b[1], b[0], b[3]] } else { b });
    }
}

/// IDCompositionSurface and IDCompositionVirtualSurface (#235). A draw
/// hands out a texture of the update rectangle's size, on the
/// composition device's rendering device, holding what the surface has
/// there (offset (0, 0)); EndDraw puts it back into the surface. What a
/// surface shows changes at the device's next Commit.
fn surface_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let Some(Object::DcompSurface(surface)) = object(ctx, this) else { return E_INVALIDARG };
    let whole = [0, 0, surface.pixels.width, surface.pixels.height];
    match method {
        // (update rect, iid, &object, &offset)
        "BeginDraw" => {
            put_ptr(memory, p(3), 0);
            if surface.drawing.is_some() {
                return DCOMPOSITION_ERROR_SURFACE_BEING_RENDERED;
            }
            let Some(rect) = rect_at(memory, p(1), whole) else { return E_INVALIDARG };
            // Inside the surface, and not empty (no rectangle on an empty
            // virtual surface is).
            if rect[2] > whole[2] || rect[3] > whole[3] || rect[2] <= rect[0] || rect[3] <= rect[1] {
                return E_INVALIDARG;
            }
            let (width, height) = (rect[2] - rect[0], rect[3] - rect[1]);
            if !swap_chain_fits(width, height) {
                return E_OUTOFMEMORY;
            }
            let rendering = (surface.rendering != 0).then_some(surface.rendering);
            let texture = making(ctx, rendering, || back_buffer(ctx, memory, width, height, surface.format));
            let old = surface.pixels.read(&rect);
            if let Some(id) = resource_id(ctx, texture) {
                if let Some(Data::Texture(t)) = ctx.shared.borrow_mut().d3d11.resources.get_mut(&id).map(|r| &mut r.data) {
                    fill_texture(t, &old);
                }
            }
            let hr = query(ctx, memory, texture, p(2), p(3));
            if hr != S_OK {
                release(ctx, texture);
                return hr;
            }
            if p(4) != 0 {
                let _ = memory.write_bytes(p(4), &[0; 8]);
            }
            with_surface(ctx, this, |s| {
                s.drawing = Some((texture, rect));
                s.suspended = false;
            });
            S_OK
        }
        "EndDraw" => {
            let Some((texture, rect)) = surface.drawing else { return DCOMPOSITION_ERROR_SURFACE_NOT_BEING_RENDERED };
            let drawn = {
                let shared = ctx.shared.borrow();
                let state = &shared.d3d11;
                match state.objects.get(&texture) {
                    Some((Object::Resource { id, .. }, _)) => state.resources.get(id).and_then(Resource::texture).map(pipeline::picture_argb),
                    _ => None,
                }
            };
            with_surface(ctx, this, |s| {
                if let Some(drawn) = &drawn {
                    s.pixels.write(&rect, drawn);
                }
                s.drawing = None;
                s.suspended = false;
            });
            release(ctx, texture);
            S_OK
        }
        // The texture stays the program's to draw in on resuming.
        "SuspendDraw" | "ResumeDraw" => {
            if surface.drawing.is_none() || surface.suspended == (method == "SuspendDraw") {
                return DCOMPOSITION_ERROR_SURFACE_NOT_BEING_RENDERED;
            }
            with_surface(ctx, this, |s| s.suspended = method == "SuspendDraw");
            S_OK
        }
        // (scroll rect, clip rect, dx, dy)
        "Scroll" => {
            let (Some(scroll), Some(clip)) = (rect_at(memory, p(1), whole), rect_at(memory, p(2), whole)) else { return E_INVALIDARG };
            with_surface(ctx, this, |s| s.pixels.scroll(&scroll, &clip, p(3) as i32, p(4) as i32));
            S_OK
        }
        // (width, height)
        "Resize" => {
            if p(1) > VIRTUAL_LARGEST || p(2) > VIRTUAL_LARGEST {
                return E_INVALIDARG;
            }
            with_surface(ctx, this, |s| s.pixels.resize(p(1), p(2)));
            S_OK
        }
        // (rects, count)
        "Trim" => {
            let (at, count) = (p(1), p(2).min(65536));
            if at == 0 && count != 0 {
                return E_INVALIDARG;
            }
            let rects: Vec<Rect> = (0..count).filter_map(|i| rect_at(memory, at + 16 * i, whole)).collect();
            with_surface(ctx, this, |s| s.pixels.trim(&rects));
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

fn set_clip(ctx: &ApiContext, this: u32, clip: Clip) {
    let old = with_visual(ctx, this, |v| std::mem::replace(&mut v.clip, clip));
    if let Some(Clip::Object(old)) = old {
        release(ctx, old);
    }
}

/// A swap chain for composition presented: every target showing it is
/// composed again (Windows' compositor picks a new frame up without a
/// commit).
pub(super) fn presented(ctx: &ApiContext, memory: &mut dyn GuestMemory, chain: u32) {
    let targets: Vec<u32> = {
        let shared = ctx.shared.borrow();
        let objects = &shared.d3d11.objects;
        let shows = |root: u32| {
            let mut stack = vec![root];
            let mut seen = 0;
            while let Some(va) = stack.pop() {
                seen += 1;
                if seen > 4096 {
                    break;
                }
                if let Some((Object::DcompVisual(v), _)) = objects.get(&va) {
                    if v.content == chain {
                        return true;
                    }
                    stack.extend(&v.children);
                }
            }
            false
        };
        objects.iter().filter(|(_, (o, _))| matches!(o, Object::DcompTarget { root, .. } if *root != 0 && shows(*root))).map(|(va, _)| *va).collect()
    };
    for target in targets {
        compose(ctx, memory, target);
    }
}

/// OTW_TRACE_EMBED: a visual tree, each visual with its offset,
/// transform, clip and what it shows.
fn describe_tree(state: &State, root: u32) -> Vec<String> {
    let mut tree = Vec::new();
    let mut stack = vec![root];
    while let Some(va) = stack.pop() {
        if tree.len() > 32 {
            break;
        }
        let Some((Object::DcompVisual(v), _)) = state.objects.get(&va) else {
            tree.push(format!("{va:#x} not a visual"));
            continue;
        };
        let clip = match v.clip {
            Clip::Object(o) => match state.objects.get(&o) {
                Some((Object::DcompClip(r), _)) => format!("{r:?}"),
                _ => "gone".into(),
            },
            other => format!("{other:?}"),
        };
        let shows = match state.objects.get(&v.content) {
            Some((Object::SwapChain(c), _)) => {
                let texture = match state.objects.get(&c.buffer) {
                    Some((Object::Resource { id, .. }, _)) => state.resources.get(id).and_then(Resource::texture).map(|t| (t.width, t.height)),
                    _ => None,
                };
                format!("chain {}x{} alpha {} presents {} texture {texture:?}", c.width, c.height, c.alpha, c.presents)
            }
            Some((Object::DcompSurface(s), _)) => format!(
                "surface {}x{} virtual {} alpha {} tiles {} drawing {:?}",
                s.pixels.width,
                s.pixels.height,
                s.virtual_,
                s.alpha,
                s.pixels.tile_count(),
                s.drawing
            ),
            Some(_) => "not a swap chain".into(),
            None if v.content == 0 => "nothing".into(),
            None => format!("gone {:#x}", v.content),
        };
        tree.push(format!("{va:#x} at {:?} m {:?} clip {clip} {shows} children {:x?}", v.offset, v.transform, v.children));
        stack.extend(v.children.iter().rev());
    }
    tree
}

/// What a surface shows: its tiles, blended over what is below unless
/// its alpha is ignored.
fn surface_content(s: &Surface) -> dcomp::Content {
    let blend = s.alpha != ALPHA_IGNORE;
    s.pixels.pieces().into_iter().map(|(x, y, w, h, pixels)| (x, y, w, h, pixels, blend)).collect()
}

/// Compose a target's visual tree into its window.
fn compose(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32) {
    let Some(Object::DcompTarget { hwnd, root, .. }) = object(ctx, target) else { return };
    if root == 0 {
        return;
    }
    let (width, height) = client_size(ctx, hwnd);
    let layers = {
        let shared = ctx.shared.borrow();
        let state = &shared.d3d11;
        let visual = |va: u32| match state.objects.get(&va) {
            Some((Object::DcompVisual(v), _)) => Some(v.clone()),
            _ => None,
        };
        let clip_of = |va: u32| match state.objects.get(&va) {
            Some((Object::DcompClip(r), _)) => Some(*r),
            _ => None,
        };
        let content = |va: u32| match state.objects.get(&va) {
            Some((Object::SwapChain(chain), _)) => {
                let Some((Object::Resource { id, .. }, _)) = state.objects.get(&chain.buffer) else { return None };
                let texture = state.resources.get(id).and_then(Resource::texture)?;
                Some(vec![(0, 0, texture.width, texture.height, pipeline::picture_argb(texture), chain.alpha == ALPHA_PREMULTIPLIED)])
            }
            Some((Object::DcompSurface(s), _)) => Some(surface_content(s)),
            _ => None,
        };
        let layers = dcomp::layers(root, &visual, &clip_of, &content);
        if std::env::var_os("OTW_TRACE_EMBED").is_some() {
            let list: Vec<String> = layers.iter().map(|l| format!("{}x{} at {:?} clip {:?} blend {} first {:#x}", l.width, l.height, &l.to_target[4..], l.clip, l.blend, l.pixels.first().copied().unwrap_or(0))).collect();
            eprintln!("[dcomp] target {target:#x} window {hwnd:#x} {width}x{height}: {list:?} tree {:?}", describe_tree(state, root));
        }
        layers
    };
    if layers.is_empty() {
        return;
    }
    // Premultiplied, with its alpha: 0 where no visual shows, as a
    // popup's rounded corners and shadow (#288). A window that shows
    // what is behind it keeps it; others drop it.
    let picture = dcomp::compose(width, height, &layers);
    if picture.is_empty() {
        return;
    }
    show(ctx, memory, hwnd, width as i32, height as i32, &picture, true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::nt6::testing::{x64, Sparse};

    fn invoke(ctx: &ApiContext, m: &mut Sparse, kind: Kind, method: &str, args: &[u64]) -> u64 {
        super::super::call(ctx, m, &format!("{}{method}", com::prefix(kind)), args).unwrap().wide.unwrap()
    }

    #[test]
    fn a_device_from_a_dxgi_device_answers_as_the_desktop_device() {
        // DeviceManagerDx::CreateDirectCompositionDevice: Create3 (or 2)
        // with IDCompositionDesktopDevice, then IDCompositionDevice2.
        let (ctx, mut m) = x64();
        let (device, _) = create_device_pair(&ctx, &mut m);
        let Some(Object::Device { dxgi, .. }) = object(&ctx, device) else { panic!("a device") };
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::IDCOMPOSITIONDESKTOPDEVICE));
        let hr = super::super::call(&ctx, &mut m, "DCompositionCreateDevice3", &[u64::from(dxgi), 0x9000, 0x9100]).unwrap().wide.unwrap();
        assert_eq!(hr, S_OK);
        let dcomp = get_ptr(&mut m, 0x9100);
        assert!(matches!(object(&ctx, dcomp), Some(Object::DcompDevice { .. })));
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::IDCOMPOSITIONDEVICE2));
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "QueryInterface", &[u64::from(dcomp), 0x9000, 0x9200]), S_OK);
        assert_eq!(get_ptr(&mut m, 0x9200), dcomp);
        // dcomp.dll is served here.
        assert!(handles("dcomp.dll", "DCompositionCreateDevice2"));
    }

    fn create_device_pair(ctx: &ApiContext, m: &mut Sparse) -> (u32, u32) {
        super::super::create_device(ctx, m, 0)
    }

    #[test]
    fn visuals_hold_what_they_show_and_let_it_go_with_them() {
        let (ctx, mut m) = x64();
        let dcomp = new_object(&ctx, &mut m, Object::DcompDevice { rendering: 0 });
        let make = |m: &mut Sparse, method: &str, at: u32| {
            assert_eq!(invoke(&ctx, m, Kind::DcompDevice, method, &[u64::from(dcomp), u64::from(at)]), S_OK);
            get_ptr(m, at)
        };
        let root = make(&mut m, "CreateVisual", 0x9000);
        let child = make(&mut m, "CreateVisual", 0x9010);
        let clip = make(&mut m, "CreateRectangleClip", 0x9020);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "AddVisual", &[u64::from(root), u64::from(child), 0, 0]), S_OK);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "SetClipObject", &[u64::from(child), u64::from(clip)]), S_OK);
        // The program lets its own references go: the tree keeps them.
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "Release", &[u64::from(child)]), 1);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompClip, "Release", &[u64::from(clip)]), 1);
        assert!(object(&ctx, clip).is_some());
        // The root goes, and with it the rest.
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "Release", &[u64::from(root)]), 0);
        assert!(object(&ctx, child).is_none());
        assert!(object(&ctx, clip).is_none());
    }

    #[test]
    fn a_composition_swap_chain_shows_through_its_target_when_it_presents() {
        // Firefox's DCLayerTree: a swap chain for composition, the
        // content of a visual under the target's root; Present (no
        // Commit) puts the new frame in the window.
        let (ctx, mut m) = x64();
        let (device, _) = create_device_pair(&ctx, &mut m);
        let hwnd = 0x1_2000;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, style: 0x9000_0000, visible: true, width: 8, height: 4, ..Default::default() });
        let mut white = crate::win32::gfx::Surface::new(8, 4, 32);
        white.pixels.fill(0xFF_FFFF);
        ctx.shared.borrow_mut().gdi.surfaces.insert(hwnd, white);
        let dcomp = new_object(&ctx, &mut m, Object::DcompDevice { rendering: 0 });
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "CreateTargetForHwnd", &[u64::from(dcomp), u64::from(hwnd), 1, 0x9000]), S_OK);
        let target = get_ptr(&mut m, 0x9000);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "CreateVisual", &[u64::from(dcomp), 0x9010]), S_OK);
        let root = get_ptr(&mut m, 0x9010);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompTarget, "SetRoot", &[u64::from(target), u64::from(root)]), S_OK);
        // DXGI_SWAP_CHAIN_DESC1 of a 4x2 BGRA swap chain, premultiplied.
        let mut desc = vec![0u8; 48];
        for (at, v) in [(0, 4u32), (4, 2), (8, format::B8G8R8A8_UNORM), (16, 1), (24, 0x20), (28, 2), (40, ALPHA_PREMULTIPLIED)] {
            desc[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        let _ = m.write_bytes(0x8000, &desc);
        let factory = singleton(&ctx, &mut m, Kind::Factory);
        let hr = invoke(&ctx, &mut m, Kind::Factory, "CreateSwapChainForComposition", &[u64::from(factory), u64::from(device), 0x8000, 0, 0x9020]);
        assert_eq!(hr, S_OK);
        let chain = get_ptr(&mut m, 0x9020);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "SetContent", &[u64::from(root), u64::from(chain)]), S_OK);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "SetOffsetX", &[u64::from(root), 0]), S_OK);
        // Fill the back buffer with opaque green, then present.
        let Some(Object::SwapChain(c)) = object(&ctx, chain) else { panic!("a swap chain") };
        let id = resource_id(&ctx, c.buffer).unwrap();
        if let Some(Data::Texture(t)) = ctx.shared.borrow_mut().d3d11.resources.get_mut(&id).map(|r| &mut r.data) {
            for texel in t.data[0].chunks_exact_mut(4) {
                texel.copy_from_slice(&0xFF00_FF00u32.to_le_bytes());
            }
        }
        assert_eq!(invoke(&ctx, &mut m, Kind::SwapChain, "Present", &[u64::from(chain), 0, 0]), S_OK);
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.surfaces.get(&hwnd).expect("the window's surface");
        assert_eq!(surface.pixels[0] & 0xFF_FFFF, 0x00FF00);
        assert_eq!(surface.pixels[(surface.width + 3) as usize] & 0xFF_FFFF, 0x00FF00);
        // Beyond the 4x2 swap chain, nothing: black.
        assert_eq!(surface.pixels[5] & 0xFF_FFFF, 0);
    }

    /// A window of 8x4, white, and a DirectComposition device over a
    /// Direct3D device (as Firefox's DeviceManagerDx makes it).
    fn window_and_device(ctx: &ApiContext, m: &mut Sparse) -> (u32, u32, u32) {
        let (device, _) = create_device_pair(ctx, m);
        let hwnd = 0x1_2000;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, style: 0x9000_0000, visible: true, width: 8, height: 4, ..Default::default() });
        let mut white = crate::win32::gfx::Surface::new(8, 4, 32);
        white.pixels.fill(0xFF_FFFF);
        ctx.shared.borrow_mut().gdi.surfaces.insert(hwnd, white);
        let Some(Object::Device { dxgi, .. }) = object(ctx, device) else { panic!("a device") };
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::IDCOMPOSITIONDESKTOPDEVICE));
        assert_eq!(super::super::call(ctx, m, "DCompositionCreateDevice3", &[u64::from(dxgi), 0x9000, 0x9100]).unwrap().wide.unwrap(), S_OK);
        (device, get_ptr(m, 0x9100), hwnd)
    }

    /// Fill a texture object's pixels with `argb` (RGBA texels).
    fn paint(ctx: &ApiContext, texture: u32, argb: u32) {
        let id = resource_id(ctx, texture).unwrap();
        if let Some(Data::Texture(t)) = ctx.shared.borrow_mut().d3d11.resources.get_mut(&id).map(|r| &mut r.data) {
            let b = argb.to_le_bytes();
            for texel in t.data[0].chunks_exact_mut(4) {
                texel.copy_from_slice(&[b[2], b[1], b[0], b[3]]);
            }
        }
    }

    fn put_rect(m: &mut Sparse, at: u32, r: [u32; 4]) {
        for (i, v) in r.iter().enumerate() {
            let _ = m.write_u32(at + 4 * i as u32, *v);
        }
    }

    /// Firefox's DCLayerTree with the layer compositor
    /// (gfx.webrender.compositor): a 1M x 1M virtual surface, the content
    /// of a visual moved back by 512K, drawn through BeginDraw on the
    /// part a tile covers, shown at the next Commit (#235).
    #[test]
    fn a_virtual_surface_shows_what_was_drawn_between_begin_draw_and_end_draw_on_commit() {
        const FAR: u32 = 512 * 1024;
        let (ctx, mut m) = x64();
        let (device, dcomp, hwnd) = window_and_device(&ctx, &mut m);
        let call = |m: &mut Sparse, kind, method, args: &[u64]| invoke(&ctx, m, kind, method, args);
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateTargetForHwnd", &[u64::from(dcomp), u64::from(hwnd), 1, 0x9200]), S_OK);
        let target = get_ptr(&mut m, 0x9200);
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateVisual", &[u64::from(dcomp), 0x9210]), S_OK);
        let visual = get_ptr(&mut m, 0x9210);
        assert_eq!(call(&mut m, Kind::DcompTarget, "SetRoot", &[u64::from(target), u64::from(visual)]), S_OK);
        let args = [u64::from(dcomp), 1 << 20, 1 << 20, u64::from(format::R8G8B8A8_UNORM), u64::from(ALPHA_PREMULTIPLIED), 0x9220];
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateVirtualSurface", &args), S_OK);
        let surface = get_ptr(&mut m, 0x9220);
        // It answers as a virtual surface, and as a surface.
        let _ = m.write_bytes(0x9300, &com::guid_bytes(com::IDCOMPOSITIONVIRTUALSURFACE));
        assert_eq!(call(&mut m, Kind::DcompVirtualSurface, "QueryInterface", &[u64::from(surface), 0x9300, 0x9310]), S_OK);
        assert_eq!(get_ptr(&mut m, 0x9310), surface);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetContent", &[u64::from(visual), u64::from(surface)]), S_OK);
        // The visual's transform moves the surface's (512K, 512K) to the
        // window's (2, 1).
        let matrix = [1.0f32, 0.0, 0.0, 1.0, 2.0 - FAR as f32, 1.0 - FAR as f32];
        for (i, v) in matrix.iter().enumerate() {
            let _ = m.write_bytes(0x9400 + 4 * i as u32, &v.to_le_bytes());
        }
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetTransform", &[u64::from(visual), 0x9400]), S_OK);

        // BeginDraw over a 3x2 rectangle there hands out a texture of
        // that size, on the rendering device (ANGLE's
        // EGL_D3D_TEXTURE_ANGLE refuses another device's), offset (0, 0).
        put_rect(&mut m, 0x9500, [FAR, FAR, FAR + 3, FAR + 2]);
        let _ = m.write_bytes(0x9520, &com::guid_bytes(com::ID3D11TEXTURE2D));
        let _ = m.write_bytes(0x9540, &[0xAA; 8]);
        assert_eq!(call(&mut m, Kind::DcompVirtualSurface, "BeginDraw", &[u64::from(surface), 0x9500, 0x9520, 0x9530, 0x9540]), S_OK);
        let texture = get_ptr(&mut m, 0x9530);
        let Some(Object::Resource { kind: Kind::Texture2D, desc, .. }) = object(&ctx, texture) else { panic!("a texture") };
        assert_eq!((le32(&desc, 0), le32(&desc, 4), le32(&desc, 16)), (3, 2, format::R8G8B8A8_UNORM));
        assert_ne!(le32(&desc, 32) & 0x20, 0, "bindable as a render target");
        assert_eq!(owner(&ctx, texture), Some(device));
        assert_eq!(m.read_bytes(0x9540, 8).unwrap(), [0; 8]);
        // A second BeginDraw before EndDraw is refused.
        assert_eq!(call(&mut m, Kind::DcompVirtualSurface, "BeginDraw", &[u64::from(surface), 0x9500, 0x9520, 0x9550, 0x9540]), DCOMPOSITION_ERROR_SURFACE_BEING_RENDERED);
        paint(&ctx, texture, 0xFF00_00FF);
        // Nothing shows before EndDraw and Commit.
        assert_eq!(call(&mut m, Kind::DcompVirtualSurface, "EndDraw", &[u64::from(surface)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompVirtualSurface, "EndDraw", &[u64::from(surface)]), DCOMPOSITION_ERROR_SURFACE_NOT_BEING_RENDERED);
        assert_eq!(ctx.shared.borrow().gdi.surfaces.get(&hwnd).unwrap().pixels[9] & 0xFF_FFFF, 0xFF_FFFF);
        // The program lets the texture go; the surface keeps its pixels.
        assert_eq!(call(&mut m, Kind::Texture2D, "Release", &[u64::from(texture)]), 0);
        assert_eq!(call(&mut m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        {
            let shared = ctx.shared.borrow();
            let window = shared.gdi.surfaces.get(&hwnd).unwrap();
            let at = |x: u32, y: u32| window.pixels[(y * 8 + x) as usize] & 0xFF_FFFF;
            assert_eq!((at(2, 1), at(4, 2), at(1, 1), at(5, 1), at(2, 3)), (0xFF, 0xFF, 0, 0, 0));
        }

        // A second draw over part of it finds what was drawn there.
        put_rect(&mut m, 0x9500, [FAR + 2, FAR, FAR + 4, FAR + 1]);
        assert_eq!(call(&mut m, Kind::DcompVirtualSurface, "BeginDraw", &[u64::from(surface), 0x9500, 0x9520, 0x9530, 0x9540]), S_OK);
        let texture = get_ptr(&mut m, 0x9530);
        let id = resource_id(&ctx, texture).unwrap();
        let before = pipeline::picture_argb(ctx.shared.borrow().d3d11.resources.get(&id).and_then(Resource::texture).unwrap());
        assert_eq!(before, [0xFF00_00FF, 0]);
        paint(&ctx, texture, 0xFF00_FF00);
        assert_eq!(call(&mut m, Kind::DcompVirtualSurface, "EndDraw", &[u64::from(surface)]), S_OK);
        // Trim to the first two columns: the rest goes.
        put_rect(&mut m, 0x9600, [FAR, FAR, FAR + 2, FAR + 2]);
        assert_eq!(call(&mut m, Kind::DcompVirtualSurface, "Trim", &[u64::from(surface), 0x9600, 1]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        let shared = ctx.shared.borrow();
        let window = shared.gdi.surfaces.get(&hwnd).unwrap();
        let at = |x: u32, y: u32| window.pixels[(y * 8 + x) as usize] & 0xFF_FFFF;
        assert_eq!((at(2, 1), at(3, 2), at(4, 1), at(5, 1), at(4, 2)), (0xFF, 0xFF, 0, 0, 0));
    }

    #[test]
    fn surfaces_are_made_only_as_direct_composition_allows() {
        let (ctx, mut m) = x64();
        let dcomp = new_object(&ctx, &mut m, Object::DcompDevice { rendering: 0 });
        let make = |m: &mut Sparse, method: &str, w: u64, h: u64, format: u32, alpha: u32| {
            let _ = m.write_bytes(0x9000, &[0xAA; 8]);
            let hr = invoke(&ctx, m, Kind::DcompDevice, method, &[u64::from(dcomp), w, h, u64::from(format), u64::from(alpha), 0x9000]);
            (hr, get_ptr(m, 0x9000))
        };
        let bgra = format::B8G8R8A8_UNORM;
        assert_eq!(make(&mut m, "CreateSurface", 0, 4, bgra, ALPHA_IGNORE), (E_INVALIDARG, 0));
        assert_eq!(make(&mut m, "CreateSurface", 4, 4, format::R32_FLOAT, ALPHA_IGNORE), (E_INVALIDARG, 0));
        // DXGI_ALPHA_MODE_STRAIGHT is not for composition.
        assert_eq!(make(&mut m, "CreateSurface", 4, 4, bgra, 2), (E_INVALIDARG, 0));
        assert_eq!(make(&mut m, "CreateSurface", 16385, 4, bgra, ALPHA_IGNORE), (E_INVALIDARG, 0));
        // A virtual one may start empty, and be as large as 2^24.
        let (hr, empty) = make(&mut m, "CreateVirtualSurface", 0, 0, bgra, ALPHA_PREMULTIPLIED);
        assert_eq!(hr, S_OK);
        assert_eq!(make(&mut m, "CreateVirtualSurface", (1 << 24) + 1, 1, bgra, ALPHA_PREMULTIPLIED), (E_INVALIDARG, 0));
        let (hr, plain) = make(&mut m, "CreateSurface", 4, 2, bgra, ALPHA_IGNORE);
        assert_eq!(hr, S_OK);
        // A plain surface is not a virtual one.
        let _ = m.write_bytes(0x9100, &com::guid_bytes(com::IDCOMPOSITIONVIRTUALSURFACE));
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurface, "QueryInterface", &[u64::from(plain), 0x9100, 0x9200]), E_NOINTERFACE);
        // BeginDraw outside the surface, or on an empty one, is refused;
        // no rectangle is the whole surface.
        let _ = m.write_bytes(0x9300, &com::guid_bytes(com::ID3D11TEXTURE2D));
        put_rect(&mut m, 0x9400, [2, 0, 5, 2]);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurface, "BeginDraw", &[u64::from(plain), 0x9400, 0x9300, 0x9500, 0]), E_INVALIDARG);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVirtualSurface, "BeginDraw", &[u64::from(empty), 0, 0x9300, 0x9500, 0]), E_INVALIDARG);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurface, "BeginDraw", &[u64::from(plain), 0, 0x9300, 0x9500, 0]), S_OK);
        let texture = get_ptr(&mut m, 0x9500);
        let Some(Object::Resource { desc, .. }) = object(&ctx, texture) else { panic!("a texture") };
        assert_eq!((le32(&desc, 0), le32(&desc, 4)), (4, 2));
        // Suspend and resume once each, only while drawing.
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurface, "SuspendDraw", &[u64::from(plain)]), S_OK);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurface, "SuspendDraw", &[u64::from(plain)]), DCOMPOSITION_ERROR_SURFACE_NOT_BEING_RENDERED);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurface, "ResumeDraw", &[u64::from(plain)]), S_OK);
        // The surface holds its draw's texture: releasing the surface
        // mid-draw lets both go.
        assert_eq!(invoke(&ctx, &mut m, Kind::Texture2D, "Release", &[u64::from(texture)]), 1);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurface, "Release", &[u64::from(plain)]), 0);
        assert!(object(&ctx, texture).is_none());
    }

    /// Firefox 161's layer compositor with
    /// gfx.webrender.layer-compositor-force-composition-surface: a
    /// window-sized surface per layer, the visual its only holder, drawn
    /// in through BeginDraw / EndDraw and shown at Commit (#235).
    #[test]
    fn a_surface_the_program_let_go_of_lives_on_in_its_visual_and_shows_what_was_drawn() {
        let (ctx, mut m) = x64();
        let (_, dcomp, hwnd) = window_and_device(&ctx, &mut m);
        let call = |m: &mut Sparse, kind, method, args: &[u64]| invoke(&ctx, m, kind, method, args);
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateTargetForHwnd", &[u64::from(dcomp), u64::from(hwnd), 1, 0x9200]), S_OK);
        let target = get_ptr(&mut m, 0x9200);
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateVisual", &[u64::from(dcomp), 0x9210]), S_OK);
        let visual = get_ptr(&mut m, 0x9210);
        assert_eq!(call(&mut m, Kind::DcompTarget, "SetRoot", &[u64::from(target), u64::from(visual)]), S_OK);
        let args = [u64::from(dcomp), 8, 4, u64::from(format::R8G8B8A8_UNORM), u64::from(ALPHA_PREMULTIPLIED), 0x9220];
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateSurface", &args), S_OK);
        let surface = get_ptr(&mut m, 0x9220);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetContent", &[u64::from(visual), u64::from(surface)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompSurface, "Release", &[u64::from(surface)]), 1);
        // The whole surface, then its right half again.
        let _ = m.write_bytes(0x9520, &com::guid_bytes(com::ID3D11TEXTURE2D));
        for (rect, color) in [([0, 0, 8, 4], 0xFF00_00FFu32), ([4, 0, 8, 4], 0x8000_8000)] {
            put_rect(&mut m, 0x9500, rect);
            assert_eq!(call(&mut m, Kind::DcompSurface, "BeginDraw", &[u64::from(surface), 0x9500, 0x9520, 0x9530, 0x9540]), S_OK);
            let texture = get_ptr(&mut m, 0x9530);
            paint(&ctx, texture, color);
            assert_eq!(call(&mut m, Kind::DcompSurface, "EndDraw", &[u64::from(surface)]), S_OK);
            assert_eq!(call(&mut m, Kind::Texture2D, "Release", &[u64::from(texture)]), 0);
        }
        assert_eq!(call(&mut m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        {
            let shared = ctx.shared.borrow();
            let window = shared.gdi.surfaces.get(&hwnd).unwrap();
            // Premultiplied: half-transparent green over nothing.
            assert_eq!((window.pixels[0] & 0xFF_FFFF, window.pixels[5] & 0xFF_FFFF), (0xFF, 0x8000));
        }
        // The visual lets it go, and with it the surface.
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetContent", &[u64::from(visual), 0]), S_OK);
        assert!(object(&ctx, surface).is_none());
    }
}
