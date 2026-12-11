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

use super::super::dcomp::{self, Clip, Visual};
use super::*;

/// DXGI_ALPHA_MODE_PREMULTIPLIED.
const ALPHA_PREMULTIPLIED: u32 = 1;

/// DCompositionCreateDevice(2, 3)(rendering device, iid, &device). The
/// rendering device (an IDXGIDevice or ID3D11Device, or none) is not
/// needed: composition reads the swap chains' pictures on the CPU.
pub(super) fn create_device(ctx: &ApiContext, memory: &mut dyn GuestMemory, _rendering: u32, iid: u32, out: u32) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    let va = new_object(ctx, memory, Object::DcompDevice);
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
        // (window, topmost, &target)
        "CreateTargetForHwnd" => {
            let va = new_object(ctx, memory, Object::DcompTarget { device: this, hwnd: p(1), root: 0 });
            put_ptr(memory, p(3), va);
            S_OK
        }
        _ => {
            // Surfaces, transforms, effects and animations are not there.
            let out = match method {
                "CreateSurface" | "CreateVirtualSurface" => p(5),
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
            Some(_) => "not a swap chain".into(),
            None if v.content == 0 => "nothing".into(),
            None => format!("gone {:#x}", v.content),
        };
        tree.push(format!("{va:#x} at {:?} m {:?} clip {clip} {shows} children {:x?}", v.offset, v.transform, v.children));
        stack.extend(v.children.iter().rev());
    }
    tree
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
        let content = |va: u32| {
            let Some((Object::SwapChain(chain), _)) = state.objects.get(&va) else { return None };
            let Some((Object::Resource { id, .. }, _)) = state.objects.get(&chain.buffer) else { return None };
            let texture = state.resources.get(id).and_then(Resource::texture)?;
            Some((texture.width, texture.height, pipeline::picture_argb(texture), chain.alpha == ALPHA_PREMULTIPLIED))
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
        assert!(matches!(object(&ctx, dcomp), Some(Object::DcompDevice)));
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
        let dcomp = new_object(&ctx, &mut m, Object::DcompDevice);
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
        let dcomp = new_object(&ctx, &mut m, Object::DcompDevice);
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
}
