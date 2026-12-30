//! DirectComposition (`dcomp.dll`) on OTW's Direct3D 11 (#206): the
//! device, its targets (a window each), visuals, rectangle clips,
//! transform objects, effect groups and animations (#378): an animated
//! property takes its animation's value on the composition clock (the
//! performance counter's, in seconds) at each composition. A target's picture is its visual tree composed
//! (`dcomp::compose`) when the device commits and when a swap chain for
//! composition presents, and goes into the target's window like a swap
//! chain's frame (`api::show`):
//! for Firefox's GPU process, a compositor window that shows in the
//! browser process's window (`embed`).
//!
//! Firefox's GPU process needs this device before it makes its
//! compositor window at all: without one, WebRender's ANGLE compositor
//! reports "RcANGLE(no compositor window)".

use super::super::dcomp::{self, Animation, AnimationError, Bound, Clip, EffectGroup, Pixels, Rect, RectClip, Segment, Transform, Visual};
use super::*;

/// DXGI_ALPHA_MODE_PREMULTIPLIED.
const ALPHA_PREMULTIPLIED: u32 = 1;
/// DXGI_ALPHA_MODE_IGNORE.
const ALPHA_IGNORE: u32 = 3;

/// BeginDraw on a surface already being drawn.
const DCOMPOSITION_ERROR_SURFACE_BEING_RENDERED: u64 = 0x8898_0801;
/// EndDraw (or SuspendDraw, ResumeDraw) on one that is not.
const DCOMPOSITION_ERROR_SURFACE_NOT_BEING_RENDERED: u64 = 0x8898_0802;

/// A call an object's state does not allow (an animation after End).
const E_UNEXPECTED: u64 = 0x8000_FFFF;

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

/// What IDCompositionDevice's CreateSurfaceFromHandle and
/// CreateSurfaceFromHwnd make (#379): an IUnknown a visual shows. It has
/// no pixels of its own: it shows the swap chain made for the
/// composition surface handle (by its `surface_handles` id; Firefox's
/// video overlay presents its decoded frames so), or the window's
/// picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Handle(u32),
    Window(u32),
}

/// The formats a composition surface may have.
fn surface_format(format: u32) -> bool {
    matches!(format, format::B8G8R8A8_UNORM | format::R8G8B8A8_UNORM | format::R16G16B16A16_FLOAT)
}

/// DCompositionCreateDevice(2, 3)(rendering device, iid, &device). The
/// rendering device (an IDXGIDevice or ID3D11Device, or none) is not
/// needed: composition reads the swap chains' pictures on the CPU. The
/// IID and the out at whole addresses (#2028). Each makes an
/// IDCompositionDevice, and all but the first (`first`) an
/// IDCompositionDesktopDevice; asked for any other interface, IUnknown
/// and IDCompositionDevice2 too, they answer E_NOINTERFACE
/// (`dcomp3020.c`, #3020).
pub(super) fn create_device(ctx: &ApiContext, memory: &mut dyn GuestMemory, first: bool, rendering: u32, iid: u64, out: u64) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    let asked = bytes_at(memory, iid, 16);
    let old = asked == com::guid_bytes(com::IDCOMPOSITIONDEVICE);
    if !old && (first || asked != com::guid_bytes(com::IDCOMPOSITIONDESKTOPDEVICE)) {
        put_ptr_at(memory, out, 0);
        return E_NOINTERFACE;
    }
    // Surfaces hand out textures of this device to draw in: ANGLE takes
    // only its own device's (EGL_D3D_TEXTURE_ANGLE).
    let rendering = if rendering == 0 { 0 } else { device_of(ctx, rendering).unwrap_or(0) };
    let made = if old { Object::DcompFirstDevice { rendering } } else { Object::DcompDevice { rendering } };
    let va = new_object(ctx, memory, made);
    put_ptr_at(memory, out, va);
    S_OK
}

/// DCompositionCreateSurfaceHandle(access, security attributes,
/// &handle): an NT handle the program closes with CloseHandle, for
/// IDXGIFactoryMedia to make a swap chain for and
/// CreateSurfaceFromHandle to make a surface showing it (#379).
pub(super) fn create_surface_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    let pid = ctx.shared.borrow().pid;
    // (None: no value left, #1479.)
    let Some(handle) = crate::win32::kobj::with(|k| k.create(pid, crate::win32::kobj::Object::Event { manual: true, signaled: false })) else {
        return E_OUTOFMEMORY;
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<State>();
        state.next_surface_handle += 1;
        let id = state.next_surface_handle;
        state.surface_handles.insert(handle, id);
    }
    put_ptr_at(memory, out, handle);
    S_OK
}

/// The id of a composition surface handle, if `handle` is one.
fn surface_handle(ctx: &ApiContext, handle: u32) -> Option<u32> {
    ctx.shared.borrow().ext.get::<State>().surface_handles.get(&handle).copied()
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
            if v.transform_object != 0 {
                held.push(v.transform_object);
            }
            if v.effect != 0 {
                held.push(v.effect);
            }
            held
        }
        Object::DcompEffectGroup(g) if g.transform != 0 => vec![g.transform],
        Object::DcompTransform(t) => t.members().to_vec(),
        Object::DcompTarget { root, .. } if *root != 0 => vec![*root],
        Object::DcompSurface(Surface { drawing: Some((texture, _)), .. }) => vec![*texture],
        _ => Vec::new(),
    }
}

/// A float argument after `this`: in XMM1 on x64, S0 on ARM64, on the
/// stack for a 32-bit program.
fn float_arg(memory: &mut dyn GuestMemory, a: &[u64]) -> f32 {
    float_at(memory, a, 1)
}

/// Where a method's only float argument is: argument `position` (`this`
/// is 0) of a 32-bit call, on its stack slot (None); on x64 in the XMM
/// register of its position; on ARM64 in S0, the first float register,
/// whatever integers come before it.
fn float_register(arm64: bool, x64: bool, position: usize) -> Option<usize> {
    if arm64 {
        Some(0)
    } else if x64 {
        Some(position)
    } else {
        None
    }
}

/// The float argument at `position` of a method with no other float
/// argument (SetMatrixElement's value is third after `this`).
fn float_at(memory: &mut dyn GuestMemory, a: &[u64], position: usize) -> f32 {
    let x64 = ptr(memory) == 8;
    match float_register(memory.is_arm64(), x64, position) {
        Some(register) => f32::from_bits(memory.xmm(register) as u32),
        None => f32::from_bits(a.get(position).copied().unwrap_or(0) as u32),
    }
}

/// An argument's type, for where a call passes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Arg {
    /// A pointer or a 32-bit integer (the video context's stream
    /// methods have them before their floats, #391).
    Int,
    /// A 64-bit integer (a LARGE_INTEGER).
    I64,
    F32,
    F64,
}

impl Arg {
    fn float(self) -> bool {
        matches!(self, Arg::F32 | Arg::F64)
    }
}

/// Where an argument is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// `a[i]`: a register or stack slot.
    Slot(usize),
    /// `a[i]` and `a[i + 1]`: 32-bit stack slots, low half first.
    Slots(usize),
    /// A float register (XMMn, Vn).
    Register(usize),
}

/// Where the arguments after `this` of a call with `signature` are: a
/// 32-bit program pushes each on the stack (a double or a 64-bit integer
/// taking two slots); x64 puts the first four arguments in RCX, RDX,
/// R8, R9 or XMM0-3 by position and the rest on the stack, a slot each;
/// ARM64 counts its integer (X0-X7) and float (V0-V7) registers apart.
fn places(arm64: bool, x64: bool, signature: &[Arg]) -> Vec<Place> {
    let (mut slot, mut float) = (1, 0);
    let mut out = Vec::new();
    for (i, arg) in signature.iter().enumerate() {
        let position = i + 1;
        out.push(if arm64 {
            if arg.float() {
                float += 1;
                Place::Register(float - 1)
            } else {
                slot += 1;
                Place::Slot(slot - 1)
            }
        } else if x64 {
            if arg.float() && position < 4 { Place::Register(position) } else { Place::Slot(position) }
        } else if matches!(arg, Arg::I64 | Arg::F64) {
            slot += 2;
            Place::Slots(slot - 2)
        } else {
            slot += 1;
            Place::Slot(slot - 1)
        });
    }
    out
}

/// The arguments after `this` of a call with `signature`, as their bits
/// (a float's in the low 32).
pub(super) fn arguments(memory: &mut dyn GuestMemory, a: &[u64], signature: &[Arg]) -> Vec<u64> {
    let x64 = ptr(memory) == 8;
    let slot = |i: usize| a.get(i).copied().unwrap_or(0);
    places(memory.is_arm64(), x64, signature)
        .into_iter()
        .zip(signature)
        .map(|(place, arg)| {
            let bits = match place {
                Place::Slot(i) => slot(i),
                Place::Slots(i) => (slot(i) & 0xFFFF_FFFF) | (slot(i + 1) << 32),
                Place::Register(r) => memory.xmm(r),
            };
            if *arg == Arg::F32 { bits & 0xFFFF_FFFF } else { bits }
        })
        .collect()
}

/// `n` FLOATs (a matrix, a rectangle) at a whole address: a 64-bit
/// program's may be above 4 GiB (#2028).
fn floats(memory: &mut dyn GuestMemory, at: u64, n: usize) -> Vec<f32> {
    (0..n).map(|i| f32::from_bits(memory.read_u32_at(at + 4 * i as u64).unwrap_or(0))).collect()
}

fn with_visual<R>(ctx: &ApiContext, va: u32, f: impl FnOnce(&mut Visual) -> R) -> Option<R> {
    match ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&va) {
        Some((Object::DcompVisual(v), _)) => Some(f(v)),
        _ => None,
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    match kind {
        Kind::DcompDevice | Kind::DcompFirstDevice => device_call(ctx, memory, method, this, a),
        Kind::DcompTarget => match method {
            "SetRoot" => {
                let root = p(1);
                if root != 0 {
                    add_ref(ctx, root);
                }
                let old = match ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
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
        // (width, height, format, alpha mode, &surface)
        Kind::DcompSurfaceFactory => {
            let rendering = match object(ctx, this) {
                Some(Object::DcompSurfaceFactory { rendering }) => rendering,
                _ => 0,
            };
            create_surface(ctx, memory, rendering, method == "CreateVirtualSurface", a)
        }
        Kind::FactoryMedia => media_call(ctx, memory, method, a),
        Kind::DcompClip => {
            if let Some(index) = com::CLIP_SETTERS.iter().position(|(animation, _)| *animation == method) {
                return bind(ctx, this, index as u32, p(1));
            }
            let Some(index) = com::CLIP_SETTERS.iter().position(|(_, value)| *value == method) else { return E_NOTIMPL };
            unbind(ctx, this, index as u32);
            let value = float_arg(memory, a);
            if let Some((Object::DcompClip(c), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
                if index < 4 {
                    c.rect[index] = value;
                } else {
                    c.radii[index - 4] = value;
                }
            }
            S_OK
        }
        Kind::DcompTranslate
        | Kind::DcompScale
        | Kind::DcompRotate
        | Kind::DcompSkew
        | Kind::DcompMatrix
        | Kind::DcompTransformGroup
        | Kind::DcompTranslate3D
        | Kind::DcompScale3D
        | Kind::DcompRotate3D
        | Kind::DcompMatrix3D
        | Kind::DcompTransform3DGroup => transform_call(ctx, memory, kind, method, this, a),
        Kind::DcompEffectGroup => effect_call(ctx, memory, method, this, a),
        Kind::DcompAnimation => animation_call(ctx, memory, method, this, a),
        _ => E_NOTIMPL,
    }
}

/// The composition clock (#378): the performance counter's (a million
/// a second, from the machine's start), in seconds.
fn clock() -> f64 {
    crate::win32::clock::uptime_us() as f64 / 1e6
}

/// Bind the animation object `animation` to `this`'s property
/// `property` (#378): a copy of its function as it is now, started at
/// the next Commit.
fn bind(ctx: &ApiContext, this: u32, property: u32, animation: u32) -> u64 {
    let Some(Object::DcompAnimation(function)) = object(ctx, animation) else { return E_INVALIDARG };
    ctx.shared.borrow_mut().ext.get_mut::<State>().animated.insert((this, property), Bound::new(function));
    S_OK
}

/// A property set to a value is no longer animated.
fn unbind(ctx: &ApiContext, this: u32, property: u32) {
    ctx.shared.borrow_mut().ext.get_mut::<State>().animated.remove(&(this, property));
}

/// `va`'s animated properties and their values at `now`.
fn animated(state: &State, va: u32, now: f64) -> Vec<(u32, f32)> {
    state.animated.range((va, 0)..=(va, u32::MAX)).filter_map(|(&(_, property), bound)| Some((property, bound.value(now)?))).collect()
}

/// IDCompositionEffectGroup (#378): its opacity and 3D transform.
fn effect_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let update = |f: &mut dyn FnMut(&mut EffectGroup)| {
        if let Some((Object::DcompEffectGroup(g), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
            f(g);
        }
    };
    match method {
        "SetOpacity" => {
            let value = float_arg(memory, a);
            unbind(ctx, this, 0);
            update(&mut |g| g.opacity = value);
            S_OK
        }
        "SetOpacityAnimation" => bind(ctx, this, 0, p(1)),
        // (IDCompositionTransform3D*): any transform object; null: none.
        "SetTransform3D" => {
            let transform = p(1);
            if transform != 0 && !matches!(object(ctx, transform), Some(Object::DcompTransform(_))) {
                return E_INVALIDARG;
            }
            if transform != 0 {
                add_ref(ctx, transform);
            }
            let mut old = 0;
            update(&mut |g| old = std::mem::replace(&mut g.transform, transform));
            if old != 0 {
                release(ctx, old);
            }
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

/// IDCompositionAnimation (#378): its function's segments, in order of
/// their begin offsets, and its end.
fn animation_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let Some(Object::DcompAnimation(mut function)) = object(ctx, this) else { return E_INVALIDARG };
    let f32_of = |bits: u64| f32::from_bits(bits as u32);
    let result = match method {
        "Reset" => {
            function.reset();
            Ok(())
        }
        // (LARGE_INTEGER): performance counter ticks.
        "SetAbsoluteBeginTime" => {
            if function.end.is_some() {
                Err(AnimationError::Ended)
            } else {
                let ticks = arguments(memory, a, &[Arg::I64])[0] as i64;
                function.begin = Some(ticks as f64 / 1e6);
                Ok(())
            }
        }
        // (begin offset, four floats)
        "AddCubic" | "AddSinusoidal" => {
            let v = arguments(memory, a, &[Arg::F64, Arg::F32, Arg::F32, Arg::F32, Arg::F32]);
            let coefficients = [f32_of(v[1]), f32_of(v[2]), f32_of(v[3]), f32_of(v[4])];
            let segment = if method == "AddCubic" { Segment::Cubic(coefficients) } else { Segment::Sinusoidal(coefficients) };
            function.add(f64::from_bits(v[0]), segment)
        }
        // (begin offset, duration to repeat)
        "AddRepeat" => {
            let v = arguments(memory, a, &[Arg::F64, Arg::F64]);
            function.add(f64::from_bits(v[0]), Segment::Repeat(f64::from_bits(v[1])))
        }
        // (end offset, end value)
        "End" => {
            let v = arguments(memory, a, &[Arg::F64, Arg::F32]);
            function.end(f64::from_bits(v[0]), f32_of(v[1]))
        }
        _ => return E_NOTIMPL,
    };
    match result {
        Ok(()) => {
            if let Some((Object::DcompAnimation(f), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
                *f = function;
            }
            S_OK
        }
        Err(AnimationError::Order) => E_INVALIDARG,
        Err(AnimationError::Ended) => E_UNEXPECTED,
    }
}

fn device_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // A pointer whole (a 64-bit program's may be above 4 GiB, #2028).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    match method {
        "Commit" => {
            let targets: Vec<u32> = ctx
                .shared
                .borrow()
                .ext.get::<State>()
                .objects
                .iter()
                .filter(|(_, (o, _))| matches!(o, Object::DcompTarget { device, .. } if *device == this))
                .map(|(va, _)| *va)
                .collect();
            // Animations bound since the last Commit start now (#378).
            let now = clock();
            for bound in ctx.shared.borrow_mut().ext.get_mut::<State>().animated.values_mut() {
                if bound.start.is_none() {
                    bound.start = Some(now);
                }
            }
            for target in targets {
                compose(ctx, memory, target);
            }
            S_OK
        }
        "WaitForCommitCompletion" => S_OK,
        // (&valid): the device is never lost.
        "CheckDeviceState" => {
            if w(1) == 0 {
                return E_INVALIDARG;
            }
            let _ = memory.write_u32_at(w(1), 1);
            S_OK
        }
        // DCOMPOSITION_FRAME_STATISTICS: five 8-byte fields.
        "GetFrameStatistics" => {
            let _ = memory.write_bytes_at(w(1), &[0; 40]);
            S_OK
        }
        "CreateVisual" => {
            let va = new_object(ctx, memory, Object::DcompVisual(Visual::default()));
            put_ptr_at(memory, w(1), va);
            S_OK
        }
        "CreateRectangleClip" => {
            let va = new_object(ctx, memory, Object::DcompClip(RectClip::default()));
            put_ptr_at(memory, w(1), va);
            S_OK
        }
        // (&effect group): opacity 1, no transform (#378).
        "CreateEffectGroup" | "CreateAnimation" => {
            if w(1) == 0 {
                return E_POINTER;
            }
            let made = if method == "CreateEffectGroup" {
                Object::DcompEffectGroup(EffectGroup::default())
            } else {
                Object::DcompAnimation(Animation::default())
            };
            let va = new_object(ctx, memory, made);
            put_ptr_at(memory, w(1), va);
            S_OK
        }
        // (&transform): each one that changes nothing until its
        // properties are set (#377).
        "CreateTranslateTransform" | "CreateScaleTransform" | "CreateRotateTransform" | "CreateSkewTransform"
        | "CreateMatrixTransform" | "CreateTranslateTransform3D" | "CreateScaleTransform3D" | "CreateRotateTransform3D"
        | "CreateMatrixTransform3D" => {
            if w(1) == 0 {
                return E_POINTER;
            }
            let transform = match method {
                "CreateTranslateTransform" => Transform::translate(),
                "CreateScaleTransform" => Transform::scale(),
                "CreateRotateTransform" => Transform::rotate(),
                "CreateSkewTransform" => Transform::skew(),
                "CreateMatrixTransform" => Transform::matrix(),
                "CreateTranslateTransform3D" => Transform::translate_3d(),
                "CreateScaleTransform3D" => Transform::scale_3d(),
                "CreateRotateTransform3D" => Transform::rotate_3d(),
                _ => Transform::matrix_3d(),
            };
            let va = new_object(ctx, memory, Object::DcompTransform(transform));
            put_ptr_at(memory, w(1), va);
            S_OK
        }
        // (transforms, count, &group): the transforms applied first to
        // last; the group holds them, and sees later changes to them.
        "CreateTransformGroup" | "CreateTransform3DGroup" => {
            let (list, count, out) = (w(1), p(2), w(3));
            if out == 0 {
                return E_POINTER;
            }
            put_ptr_at(memory, out, 0);
            if list == 0 || count == 0 || count > 4096 {
                return E_INVALIDARG;
            }
            let two_d = method == "CreateTransformGroup";
            let size = u64::from(ptr(memory));
            let members: Vec<u32> = (0..u64::from(count)).map(|i| memory.read_ptr_at(list + i * size).unwrap_or(0) as u32).collect();
            let fits = |va: &u32| match object(ctx, *va) {
                Some(Object::DcompTransform(t)) => !two_d || t.is_2d(),
                _ => false,
            };
            if !members.iter().all(fits) {
                return E_INVALIDARG;
            }
            for &member in &members {
                add_ref(ctx, member);
            }
            let group = if two_d { Transform::Group(members) } else { Transform::Group3D(members) };
            let va = new_object(ctx, memory, Object::DcompTransform(group));
            put_ptr_at(memory, out, va);
            S_OK
        }
        "CreateSurface" | "CreateVirtualSurface" => {
            let rendering = match object(ctx, this) {
                Some(Object::DcompDevice { rendering } | Object::DcompFirstDevice { rendering }) => rendering,
                _ => 0,
            };
            create_surface(ctx, memory, rendering, method == "CreateVirtualSurface", a)
        }
        // (rendering device, &factory): surfaces whose draw textures are
        // that device's, not the composition device's (#379).
        "CreateSurfaceFactory" => {
            put_ptr_at(memory, w(2), 0);
            if w(2) == 0 {
                return E_POINTER;
            }
            if p(1) == 0 {
                return E_INVALIDARG;
            }
            let rendering = device_of(ctx, p(1)).unwrap_or(0);
            let va = new_object(ctx, memory, Object::DcompSurfaceFactory { rendering });
            put_ptr_at(memory, w(2), va);
            S_OK
        }
        // (composition surface handle, &surface): shows the swap chain
        // made for the handle, from its next Present on (#379).
        "CreateSurfaceFromHandle" => {
            put_ptr_at(memory, w(2), 0);
            if w(2) == 0 {
                return E_POINTER;
            }
            let Some(id) = surface_handle(ctx, p(1)) else { return E_INVALIDARG };
            let va = new_object(ctx, memory, Object::DcompSource(Source::Handle(id)));
            put_ptr_at(memory, w(2), va);
            S_OK
        }
        // (window, &surface): shows what the window shows, as of each
        // Commit (#379).
        "CreateSurfaceFromHwnd" => {
            put_ptr_at(memory, w(2), 0);
            if w(2) == 0 {
                return E_POINTER;
            }
            if !ctx.shared.borrow().gui.windows.iter().any(|window| window.hwnd == p(1)) {
                return E_INVALIDARG;
            }
            let va = new_object(ctx, memory, Object::DcompSource(Source::Window(p(1))));
            put_ptr_at(memory, w(2), va);
            S_OK
        }
        // (window, topmost, &target)
        "CreateTargetForHwnd" => {
            let va = new_object(ctx, memory, Object::DcompTarget { device: this, hwnd: p(1), root: 0 });
            put_ptr_at(memory, w(3), va);
            S_OK
        }
        _ => {
            put_ptr_at(memory, w(1), 0);
            E_NOTIMPL
        }
    }
}

/// IDCompositionDevice2's and IDCompositionSurfaceFactory's
/// CreateSurface and CreateVirtualSurface (`a`: this, width, height,
/// format, alpha mode, &surface), drawn in with textures of `rendering`.
fn create_surface(ctx: &ApiContext, memory: &mut dyn GuestMemory, rendering: u32, virtual_: bool, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // The out whole (#2028).
    let (width, height, format, alpha, out) = (p(1), p(2), p(3), p(4), a.get(5).copied().unwrap_or(0));
    put_ptr_at(memory, out, 0);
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
    let surface = Surface { virtual_, format, alpha, rendering, pixels: Pixels::new(width, height), drawing: None, suspended: false };
    let va = new_object(ctx, memory, Object::DcompSurface(surface));
    put_ptr_at(memory, out, va);
    S_OK
}

/// IDXGIFactoryMedia (#379).
fn media_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // A pointer whole (#2028).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    match method {
        // (device, surface handle, desc1, output, &swap chain): a swap
        // chain for composition that every surface made from the handle
        // shows (Firefox's DCSurfaceVideo).
        "CreateSwapChainForCompositionSurfaceHandle" => {
            let Some(id) = surface_handle(ctx, p(2)) else {
                put_ptr_at(memory, w(5), 0);
                return E_INVALIDARG;
            };
            let hr = composition_swap_chain(ctx, memory, p(1), w(3), w(5));
            if hr != S_OK {
                return hr;
            }
            let chain = memory.read_ptr_at(w(5)).unwrap_or(0) as u32;
            // The handle's newest swap chain is the one it shows.
            for (va, (o, _)) in ctx.shared.borrow_mut().ext.get_mut::<State>().objects.iter_mut() {
                if let Object::SwapChain(c) = o {
                    if *va == chain {
                        c.surface = id;
                    } else if c.surface == id {
                        c.surface = 0;
                    }
                }
            }
            S_OK
        }
        // (device, surface handle, DXGI_DECODE_SWAP_CHAIN_DESC, YUV
        // decode buffers, output, &decode swap chain): there is no video
        // decoder, so no decode buffers to present.
        "CreateDecodeSwapChainForCompositionSurfaceHandle" => {
            put_ptr_at(memory, w(6), 0);
            DXGI_ERROR_UNSUPPORTED
        }
        _ => E_NOTIMPL,
    }
}

fn visual_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    match method {
        "SetOffsetX" | "SetOffsetY" => {
            let value = float_arg(memory, a);
            unbind(ctx, this, u32::from(method == "SetOffsetY"));
            with_visual(ctx, this, |v| if method == "SetOffsetX" { v.offset.0 = value } else { v.offset.1 = value });
            S_OK
        }
        // (IDCompositionAnimation*): property 0 is OffsetX, 1 OffsetY.
        "SetOffsetXAnimation" | "SetOffsetYAnimation" => bind(ctx, this, u32::from(method == "SetOffsetYAnimation"), p(1)),
        // (IDCompositionEffect*): an effect group or a transform object
        // (each 3D transform is an effect); null: none (#378).
        "SetEffect" => {
            let effect = p(1);
            if effect != 0 && !matches!(object(ctx, effect), Some(Object::DcompEffectGroup(_) | Object::DcompTransform(_))) {
                return E_INVALIDARG;
            }
            if effect != 0 {
                add_ref(ctx, effect);
            }
            let old = with_visual(ctx, this, |v| std::mem::replace(&mut v.effect, effect)).unwrap_or(0);
            if old != 0 {
                release(ctx, old);
            }
            S_OK
        }
        // (DCOMPOSITION_COMPOSITE_MODE)
        "SetCompositeMode" => {
            let mode = p(1);
            if !matches!(mode, dcomp::SOURCE_OVER | dcomp::DESTINATION_INVERT | dcomp::MIN_BLEND | dcomp::INHERIT) {
                return E_INVALIDARG;
            }
            with_visual(ctx, this, |v| v.composite = mode);
            S_OK
        }
        // (DCOMPOSITION_OPACITY_MODE)
        "SetOpacityMode" => {
            let mode = p(1);
            if !matches!(mode, dcomp::OPACITY_LAYER | dcomp::OPACITY_MULTIPLY | dcomp::INHERIT) {
                return E_INVALIDARG;
            }
            with_visual(ctx, this, |v| v.opacity_mode = mode);
            S_OK
        }
        // (const D2D_MATRIX_3X2_F&): in place of a transform object.
        "SetTransform" => {
            let m = floats(memory, a.get(1).copied().unwrap_or(0), 6);
            set_transform_object(ctx, this, 0);
            with_visual(ctx, this, |v| v.transform.copy_from_slice(&m));
            S_OK
        }
        // (IDCompositionTransform*): the visual keeps the object and
        // takes its matrix at each composition (#377); null: none.
        "SetTransformObject" => {
            let transform = p(1);
            if transform != 0 && !matches!(object(ctx, transform), Some(Object::DcompTransform(t)) if t.is_2d()) {
                return E_INVALIDARG;
            }
            if transform != 0 {
                add_ref(ctx, transform);
            }
            set_transform_object(ctx, this, transform);
            with_visual(ctx, this, |v| v.transform = dcomp::IDENTITY);
            S_OK
        }
        // (const D2D_RECT_F&)
        "SetClip" => {
            let r = floats(memory, a.get(1).copied().unwrap_or(0), 4);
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
        // Interpolation, border and back-face modes, the transform
        // parent: the picture is the same without them.
        _ => S_OK,
    }
}

fn with_surface<R>(ctx: &ApiContext, va: u32, f: impl FnOnce(&mut Surface) -> R) -> Option<R> {
    match ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&va) {
        Some((Object::DcompSurface(s), _)) => Some(f(s)),
        _ => None,
    }
}

/// A RECT at `at` as whole pixels; `whole` where there is none. None
/// for an empty one or one with a negative side. At a whole address
/// (#2028).
fn rect_at(memory: &mut dyn GuestMemory, at: u64, whole: Rect) -> Option<Rect> {
    if at == 0 {
        return Some(whole);
    }
    let r: Vec<i32> = (0..4).map(|i| memory.read_u32_at(at + 4 * i).unwrap_or(0) as i32).collect();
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
    // A pointer whole (#2028).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let Some(Object::DcompSurface(surface)) = object(ctx, this) else { return E_INVALIDARG };
    let whole = [0, 0, surface.pixels.width, surface.pixels.height];
    match method {
        // (update rect, iid, &object, &offset)
        "BeginDraw" => {
            put_ptr_at(memory, w(3), 0);
            if surface.drawing.is_some() {
                return DCOMPOSITION_ERROR_SURFACE_BEING_RENDERED;
            }
            let Some(rect) = rect_at(memory, w(1), whole) else { return E_INVALIDARG };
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
                if let Some(Data::Texture(t)) = ctx.shared.borrow_mut().ext.get_mut::<State>().resources.get_mut(&id).map(|r| &mut r.data) {
                    fill_texture(t, &old);
                }
            }
            let hr = query_at(ctx, memory, texture, w(2), w(3));
            if hr != S_OK {
                release(ctx, texture);
                return hr;
            }
            if w(4) != 0 {
                let _ = memory.write_bytes_at(w(4), &[0; 8]);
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
                let state = shared.ext.get::<State>();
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
            let (Some(scroll), Some(clip)) = (rect_at(memory, w(1), whole), rect_at(memory, w(2), whole)) else { return E_INVALIDARG };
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
            let (at, count) = (w(1), p(2).min(65536));
            if at == 0 && count != 0 {
                return E_INVALIDARG;
            }
            let rects: Vec<Rect> = (0..u64::from(count)).filter_map(|i| rect_at(memory, at + 16 * i, whole)).collect();
            with_surface(ctx, this, |s| s.pixels.trim(&rects));
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

fn set_transform_object(ctx: &ApiContext, this: u32, transform: u32) {
    let old = with_visual(ctx, this, |v| std::mem::replace(&mut v.transform_object, transform)).unwrap_or(0);
    if old != 0 {
        release(ctx, old);
    }
}

/// A transform object's methods (#377): its float setters, and a
/// matrix's SetMatrix and SetMatrixElement; their animation overloads
/// bind an animation to the property (#378).
fn transform_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let three_d = kind == Kind::DcompMatrix3D;
    let update = |f: &mut dyn FnMut(&mut Transform)| {
        if let Some((Object::DcompTransform(t), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
            f(t);
        }
    };
    match method {
        // (const D2D_MATRIX_3X2_F& or const D3DMATRIX&)
        "SetMatrix" => {
            let at = a.get(1).copied().unwrap_or(0);
            if at == 0 {
                return E_INVALIDARG;
            }
            let m = floats(memory, at, if three_d { 16 } else { 6 });
            ctx.shared.borrow_mut().ext.get_mut::<State>().animated.retain(|(va, _), _| *va != this);
            update(&mut |t| t.properties().copy_from_slice(&m));
            S_OK
        }
        // (row, column, value): rows 0-2 and columns 0-1 of a 3x2
        // matrix, 0-3 each of a 3D one.
        "SetMatrixElement" | "SetMatrixElementAnimation" => {
            let (row, column) = (p(1) as i32, p(2) as i32);
            let (rows, columns) = if three_d { (4, 4) } else { (3, 2) };
            if !(0..rows).contains(&row) || !(0..columns).contains(&column) {
                return E_INVALIDARG;
            }
            let property = (row * columns + column) as u32;
            if method == "SetMatrixElementAnimation" {
                return bind(ctx, this, property, p(3));
            }
            let value = float_at(memory, a, 3);
            unbind(ctx, this, property);
            update(&mut |t| t.properties()[property as usize] = value);
            S_OK
        }
        _ => {
            let setters = com::transform_setters(kind);
            if let Some(index) = setters.iter().position(|(animation, _)| *animation == method) {
                return bind(ctx, this, index as u32, p(1));
            }
            let Some(index) = setters.iter().position(|(_, value)| *value == method) else { return E_NOTIMPL };
            unbind(ctx, this, index as u32);
            let value = float_arg(memory, a);
            update(&mut |t| {
                if let Some(slot) = t.properties().get_mut(index) {
                    *slot = value;
                }
            });
            S_OK
        }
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
pub(super) fn presented(ctx: &ApiContext, chain: u32) {
    let targets: Vec<u32> = {
        let shared = ctx.shared.borrow();
        let objects = &shared.ext.get::<State>().objects;
        // A swap chain made for a composition surface handle shows
        // through the surfaces made from the handle too (#379).
        let surface = match objects.get(&chain) {
            Some((Object::SwapChain(c), _)) => c.surface,
            _ => 0,
        };
        let shows = |root: u32| {
            let mut stack = vec![root];
            let mut seen = 0;
            while let Some(va) = stack.pop() {
                seen += 1;
                if seen > 4096 {
                    break;
                }
                if let Some((Object::DcompVisual(v), _)) = objects.get(&va) {
                    let from_handle = matches!(objects.get(&v.content), Some((Object::DcompSource(Source::Handle(id)), _)) if *id != 0 && *id == surface);
                    if v.content == chain || from_handle {
                        return true;
                    }
                    stack.extend(&v.children);
                }
            }
            false
        };
        objects.iter().filter(|(_, (o, _))| matches!(o, Object::DcompTarget { root, .. } if *root != 0 && shows(*root))).map(|(va, _)| *va).collect()
    };
    // Present returns before DWM composes (Firefox turns its video
    // overlay off when a Present takes 2 ms five times in a row, #391).
    let now = clock();
    let mut shared = ctx.shared.borrow_mut();
    let pending = &mut shared.ext.get_mut::<State>().pending;
    for target in targets {
        pending.entry(target).or_insert(now);
    }
}

/// How long a presented frame waits for a Commit or vertical blank
/// before the next call composes it: a frame at 60 Hz.
const COMPOSE_WITHIN: f64 = 1.0 / 60.0;

/// Compose the targets presented to: those waiting a frame or more, or
/// (`all`, at a vertical blank) all of them.
pub(super) fn compose_due(ctx: &ApiContext, memory: &mut dyn GuestMemory, all: bool) {
    let due: Vec<u32> = {
        let shared = ctx.shared.borrow();
        let Some(state) = shared.ext.find::<State>() else { return };
        if state.pending.is_empty() {
            return;
        }
        let now = clock();
        state.pending.iter().filter(|(_, since)| all || now - **since >= COMPOSE_WITHIN).map(|(target, _)| *target).collect()
    };
    for target in due {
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
            Some((Object::DcompSource(source), _)) => format!("{source:?}"),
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
        let transform = match state.objects.get(&v.transform_object) {
            Some((Object::DcompTransform(t), _)) => format!("{t:?}"),
            _ => format!("{:?}", v.transform),
        };
        let effect = match state.objects.get(&v.effect) {
            Some((Object::DcompEffectGroup(g), _)) => format!("{g:?}"),
            Some((Object::DcompTransform(t), _)) => format!("{t:?}"),
            _ => "none".into(),
        };
        tree.push(format!(
            "{va:#x} at {:?} m {transform} clip {clip} effect {effect} composite {:#x} opacity mode {:#x} {shows} children {:x?}",
            v.offset, v.composite, v.opacity_mode, v.children
        ));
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

/// What a window shows (CreateSurfaceFromHwnd, #379): its picture,
/// opaque.
fn window_content(gdi: &crate::win32::gdi::GdiState, hwnd: u32) -> Option<dcomp::Content> {
    let surface = gdi.surfaces.get(&hwnd)?;
    let (width, height) = (surface.width.max(0) as u32, surface.height.max(0) as u32);
    if width == 0 || height == 0 {
        return None;
    }
    let pixels = surface.pixels.iter().map(|p| p | 0xFF00_0000).collect();
    Some(vec![(0, 0, width, height, pixels, false)])
}

/// Compose a target's visual tree into its window.
fn compose(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32) {
    ctx.shared.borrow_mut().ext.get_mut::<State>().pending.remove(&target);
    let Some(Object::DcompTarget { hwnd, root, .. }) = object(ctx, target) else { return };
    if root == 0 {
        return;
    }
    let (width, height) = client_size(ctx, hwnd);
    let now = clock();
    let layers = {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<State>();
        // Each object as it is now: its animated properties at their
        // animations' values (#378).
        let transform_of = |va: u32| match state.objects.get(&va) {
            Some((Object::DcompTransform(t), _)) => {
                let mut t = t.clone();
                for (property, value) in animated(state, va, now) {
                    if let Some(slot) = t.properties().get_mut(property as usize) {
                        *slot = value;
                    }
                }
                Some(t)
            }
            _ => None,
        };
        // A visual with a transform object takes its matrix as it is now.
        let visual = |va: u32| match state.objects.get(&va) {
            Some((Object::DcompVisual(v), _)) => {
                let mut v = v.clone();
                if let Some(t) = transform_of(v.transform_object) {
                    v.transform = t.matrix_of(&transform_of);
                }
                for (property, value) in animated(state, va, now) {
                    if property == 0 {
                        v.offset.0 = value;
                    } else {
                        v.offset.1 = value;
                    }
                }
                Some(v)
            }
            _ => None,
        };
        let clip_of = |va: u32| match state.objects.get(&va) {
            Some((Object::DcompClip(c), _)) => {
                let mut c = *c;
                for (property, value) in animated(state, va, now) {
                    match property {
                        0..4 => c.rect[property as usize] = value,
                        4..12 => c.radii[property as usize - 4] = value,
                        _ => {}
                    }
                }
                Some(c)
            }
            _ => None,
        };
        // An effect group's opacity and 3D transform, or a transform
        // object alone.
        let effect_of = |va: u32| match state.objects.get(&va) {
            Some((Object::DcompEffectGroup(g), _)) => {
                let opacity = animated(state, va, now).first().map_or(g.opacity, |(_, value)| *value);
                let transform = transform_of(g.transform).map(|t| t.matrix_3d_of(&transform_of));
                Some(dcomp::Effect { opacity, transform })
            }
            Some((Object::DcompTransform(_), _)) => {
                let transform = transform_of(va).map(|t| t.matrix_3d_of(&transform_of));
                Some(dcomp::Effect { opacity: 1.0, transform })
            }
            _ => None,
        };
        let chain_content = |chain: &SwapChain| {
            let Some((Object::Resource { id, .. }, _)) = state.objects.get(&chain.buffer) else { return None };
            let texture = state.resources.get(id).and_then(Resource::texture)?;
            Some(vec![(0, 0, texture.width, texture.height, pipeline::picture_argb(texture), chain.alpha == ALPHA_PREMULTIPLIED)])
        };
        let content = |va: u32| match state.objects.get(&va) {
            Some((Object::SwapChain(chain), _)) => chain_content(chain),
            Some((Object::DcompSurface(s), _)) => Some(surface_content(s)),
            Some((Object::DcompSource(Source::Handle(id)), _)) => state
                .objects
                .values()
                .find_map(|(o, _)| match o {
                    Object::SwapChain(c) if c.surface == *id => Some(c),
                    _ => None,
                })
                .and_then(chain_content),
            Some((Object::DcompSource(Source::Window(window)), _)) => window_content(&shared.gdi, *window),
            _ => None,
        };
        let layers = dcomp::layers(root, &visual, &clip_of, &content, &effect_of);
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
mod first_device_tests;
#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::nt6::testing::{x64, Sparse};

    /// A method's result: RAX for a 64-bit process, EAX for a 32-bit one.
    fn invoke(ctx: &ApiContext, m: &mut Sparse, kind: Kind, method: &str, args: &[u64]) -> u64 {
        let outcome = super::super::call(ctx, m, &format!("{}{method}", com::prefix(kind)), args).unwrap();
        outcome.wide.unwrap_or(u64::from(outcome.value))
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
        if let Some(Data::Texture(t)) = ctx.shared.borrow_mut().ext.get_mut::<State>().resources.get_mut(&id).map(|r| &mut r.data) {
            for texel in t.data[0].chunks_exact_mut(4) {
                texel.copy_from_slice(&0xFF00_FF00u32.to_le_bytes());
            }
        }
        assert_eq!(invoke(&ctx, &mut m, Kind::SwapChain, "Present", &[u64::from(chain), 0, 0]), S_OK);
        // Present returns first; the vertical blank shows the frame.
        assert_eq!(ctx.shared.borrow().gdi.surfaces.get(&hwnd).unwrap().pixels[0] & 0xFF_FFFF, 0xFF_FFFF);
        compose_due(&ctx, &mut m, true);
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
        let outcome = super::super::call(ctx, m, "DCompositionCreateDevice3", &[u64::from(dxgi), 0x9000, 0x9100]).unwrap();
        assert_eq!(outcome.wide.unwrap_or(u64::from(outcome.value)), S_OK);
        (device, get_ptr(m, 0x9100), hwnd)
    }

    /// Fill a texture object's pixels with `argb` (RGBA texels).
    fn paint(ctx: &ApiContext, texture: u32, argb: u32) {
        let id = resource_id(ctx, texture).unwrap();
        if let Some(Data::Texture(t)) = ctx.shared.borrow_mut().ext.get_mut::<State>().resources.get_mut(&id).map(|r| &mut r.data) {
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
        let before = pipeline::picture_argb(ctx.shared.borrow().ext.get::<State>().resources.get(&id).and_then(Resource::texture).unwrap());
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

    /// A DXGI_SWAP_CHAIN_DESC1 at `at`: `width` x `height` BGRA, two
    /// buffers, premultiplied (as Firefox's DCSurfaceVideo asks).
    fn chain_desc(m: &mut Sparse, at: u32, width: u32, height: u32) {
        let mut desc = vec![0u8; 48];
        for (offset, v) in [(0, width), (4, height), (8, format::B8G8R8A8_UNORM), (16, 1), (24, 0x20), (28, 2), (40, ALPHA_PREMULTIPLIED)] {
            desc[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
        }
        let _ = m.write_bytes(at, &desc);
    }

    /// A swap chain's back buffer, filled with `argb` (BGRA texels).
    fn fill_chain(ctx: &ApiContext, chain: u32, argb: u32) {
        let Some(Object::SwapChain(c)) = object(ctx, chain) else { panic!("a swap chain") };
        let id = resource_id(ctx, c.buffer).unwrap();
        if let Some(Data::Texture(t)) = ctx.shared.borrow_mut().ext.get_mut::<State>().resources.get_mut(&id).map(|r| &mut r.data) {
            for texel in t.data[0].chunks_exact_mut(4) {
                texel.copy_from_slice(&argb.to_le_bytes());
            }
        }
    }

    /// A target on the 8x4 window and its root visual.
    fn target_and_root(ctx: &ApiContext, m: &mut Sparse, dcomp: u32, hwnd: u32) -> u32 {
        assert_eq!(invoke(ctx, m, Kind::DcompDevice, "CreateTargetForHwnd", &[u64::from(dcomp), u64::from(hwnd), 1, 0x9200]), S_OK);
        let target = get_ptr(m, 0x9200);
        assert_eq!(invoke(ctx, m, Kind::DcompDevice, "CreateVisual", &[u64::from(dcomp), 0x9210]), S_OK);
        let root = get_ptr(m, 0x9210);
        assert_eq!(invoke(ctx, m, Kind::DcompTarget, "SetRoot", &[u64::from(target), u64::from(root)]), S_OK);
        root
    }

    fn window_pixel(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> u32 {
        let shared = ctx.shared.borrow();
        let window = shared.gdi.surfaces.get(&hwnd).unwrap();
        window.pixels[(y * window.width + x) as usize] & 0xFF_FFFF
    }

    /// Firefox's DCSurfaceVideo and DCSurfaceHandle (#379):
    /// DCompositionCreateSurfaceHandle, the adapter's parent asked for
    /// IDXGIFactoryMedia, a swap chain made for the handle, and a visual
    /// showing a surface made from the handle. Each Present shows the
    /// frame without a Commit, as a swap chain for composition does.
    #[test]
    fn a_swap_chain_for_a_surface_handle_shows_through_the_surface_made_from_the_handle() {
        let (ctx, mut m) = x64();
        let (device, dcomp, hwnd) = window_and_device(&ctx, &mut m);
        let root = target_and_root(&ctx, &mut m, dcomp, hwnd);
        // COMPOSITIONOBJECT_ALL_ACCESS, no security attributes.
        let export = |m: &mut Sparse, args: &[u64]| super::super::call(&ctx, m, "DCompositionCreateSurfaceHandle", args).unwrap().wide.unwrap();
        assert!(handles("dcomp.dll", "DCompositionCreateSurfaceHandle"));
        assert_eq!(export(&mut m, &[3, 0, 0]), E_POINTER);
        assert_eq!(export(&mut m, &[3, 0, 0x9700]), S_OK);
        let handle = get_ptr(&mut m, 0x9700);
        assert_ne!(handle, 0);
        // DCSurfaceVideo::CreateVideoSwapChain: adapter->GetParent(IDXGIFactoryMedia).
        let adapter = singleton(&ctx, &mut m, Kind::Adapter);
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::IDXGIFACTORYMEDIA));
        assert_eq!(invoke(&ctx, &mut m, Kind::Adapter, "GetParent", &[u64::from(adapter), 0x9000, 0x9010]), S_OK);
        let media = get_ptr(&mut m, 0x9010);
        assert!(matches!(object(&ctx, media), Some(Object::FactoryMedia)));
        // It answers for the factory's interfaces as the factory.
        let _ = m.write_bytes(0x9020, &com::guid_bytes(com::IDXGIFACTORY2));
        assert_eq!(invoke(&ctx, &mut m, Kind::FactoryMedia, "QueryInterface", &[u64::from(media), 0x9020, 0x9030]), S_OK);
        assert_eq!(get_ptr(&mut m, 0x9030), singleton(&ctx, &mut m, Kind::Factory));
        chain_desc(&mut m, 0x8000, 4, 2);
        let make = |m: &mut Sparse, handle: u32, out: u32| {
            invoke(&ctx, m, Kind::FactoryMedia, "CreateSwapChainForCompositionSurfaceHandle", &[u64::from(media), u64::from(device), u64::from(handle), 0x8000, 0, u64::from(out)])
        };
        // A handle DCompositionCreateSurfaceHandle did not give is refused.
        let _ = m.write_bytes(0x9040, &[0xAA; 8]);
        assert_eq!(make(&mut m, 0x1234, 0x9040), E_INVALIDARG);
        assert_eq!(get_ptr(&mut m, 0x9040), 0);
        assert_eq!(make(&mut m, handle, 0x9040), S_OK);
        let first = get_ptr(&mut m, 0x9040);
        assert!(matches!(object(&ctx, first), Some(Object::SwapChain(_))));
        // There is no video decoder: no decode swap chain.
        let decode = [u64::from(media), u64::from(device), u64::from(handle), 0x8000, 0, 0, 0x9050];
        let _ = m.write_bytes(0x9050, &[0xAA; 8]);
        assert_eq!(invoke(&ctx, &mut m, Kind::FactoryMedia, "CreateDecodeSwapChainForCompositionSurfaceHandle", &decode), DXGI_ERROR_UNSUPPORTED);
        assert_eq!(get_ptr(&mut m, 0x9050), 0);

        // The surface from the handle: a visual's content, which the
        // visual keeps when the program lets it go.
        let _ = m.write_bytes(0x9060, &[0xAA; 8]);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "CreateSurfaceFromHandle", &[u64::from(dcomp), 0x1234, 0x9060]), E_INVALIDARG);
        assert_eq!(get_ptr(&mut m, 0x9060), 0);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "CreateSurfaceFromHandle", &[u64::from(dcomp), u64::from(handle), 0x9060]), S_OK);
        let surface = get_ptr(&mut m, 0x9060);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "SetContent", &[u64::from(root), u64::from(surface)]), S_OK);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSource, "Release", &[u64::from(surface)]), 1);

        // Present: the frame shows at the vertical blank, no Commit needed.
        fill_chain(&ctx, first, 0xFF00_FF00);
        assert_eq!(invoke(&ctx, &mut m, Kind::SwapChain, "Present", &[u64::from(first), 0, 0]), S_OK);
        compose_due(&ctx, &mut m, true);
        assert_eq!((window_pixel(&ctx, hwnd, 0, 0), window_pixel(&ctx, hwnd, 3, 1), window_pixel(&ctx, hwnd, 4, 0)), (0x00FF00, 0x00FF00, 0));

        // DCSurfaceVideo makes a new swap chain for a new size or format
        // on the same handle: the newest is the one the surface shows.
        assert_eq!(make(&mut m, handle, 0x9070), S_OK);
        let second = get_ptr(&mut m, 0x9070);
        fill_chain(&ctx, second, 0xFFFF_0000);
        assert_eq!(invoke(&ctx, &mut m, Kind::SwapChain, "Present", &[u64::from(second), 0, 0]), S_OK);
        compose_due(&ctx, &mut m, true);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), 0xFF0000);
        // The old one presenting changes nothing.
        fill_chain(&ctx, first, 0xFF00_00FF);
        assert_eq!(invoke(&ctx, &mut m, Kind::SwapChain, "Present", &[u64::from(first), 0, 0]), S_OK);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), 0xFF0000);

        // The visual lets the surface go.
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "SetContent", &[u64::from(root), 0]), S_OK);
        assert!(object(&ctx, surface).is_none());
    }

    /// IDCompositionDevice2::CreateSurfaceFactory (#379): its surfaces
    /// hand out draw textures of the factory's device, not of the
    /// composition device's (ANGLE takes only its own device's).
    #[test]
    fn a_surface_factory_makes_surfaces_drawn_with_its_own_device() {
        let (ctx, mut m) = x64();
        let (composition_device, dcomp, hwnd) = window_and_device(&ctx, &mut m);
        let (other, _) = create_device_pair(&ctx, &mut m);
        assert_ne!(other, composition_device);
        let Some(Object::Device { dxgi, .. }) = object(&ctx, other) else { panic!("a device") };
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "CreateSurfaceFactory", &[u64::from(dcomp), 0, 0x9000]), E_INVALIDARG);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "CreateSurfaceFactory", &[u64::from(dcomp), u64::from(dxgi), 0x9000]), S_OK);
        let factory = get_ptr(&mut m, 0x9000);
        let _ = m.write_bytes(0x9010, &com::guid_bytes(com::IDCOMPOSITIONSURFACEFACTORY));
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurfaceFactory, "QueryInterface", &[u64::from(factory), 0x9010, 0x9020]), S_OK);
        assert_eq!(get_ptr(&mut m, 0x9020), factory);
        // The same rules as the device's: no empty plain surface.
        let args = |w: u64, h: u64| [u64::from(factory), w, h, u64::from(format::R8G8B8A8_UNORM), u64::from(ALPHA_PREMULTIPLIED), 0x9030];
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurfaceFactory, "CreateSurface", &args(0, 2)), E_INVALIDARG);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurfaceFactory, "CreateVirtualSurface", &args(0, 0)), S_OK);
        assert!(matches!(object(&ctx, get_ptr(&mut m, 0x9030)), Some(Object::DcompSurface(Surface { virtual_: true, .. }))));
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurfaceFactory, "CreateSurface", &args(8, 4)), S_OK);
        let surface = get_ptr(&mut m, 0x9030);
        let _ = m.write_bytes(0x9520, &com::guid_bytes(com::ID3D11TEXTURE2D));
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurface, "BeginDraw", &[u64::from(surface), 0, 0x9520, 0x9530, 0]), S_OK);
        let texture = get_ptr(&mut m, 0x9530);
        assert_eq!(owner(&ctx, texture), Some(other));
        paint(&ctx, texture, 0xFF00_00FF);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSurface, "EndDraw", &[u64::from(surface)]), S_OK);
        // The composition device shows it like its own surfaces.
        let root = target_and_root(&ctx, &mut m, dcomp, hwnd);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "SetContent", &[u64::from(root), u64::from(surface)]), S_OK);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        assert_eq!(window_pixel(&ctx, hwnd, 7, 3), 0xFF);
    }

    /// IDCompositionDevice2::CreateSurfaceFromHwnd (#379): a surface
    /// showing another window's picture, as of each Commit.
    #[test]
    fn a_surface_from_a_window_shows_the_window_at_each_commit() {
        let (ctx, mut m) = x64();
        let (_, dcomp, hwnd) = window_and_device(&ctx, &mut m);
        let shown = 0x1_3000;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: shown, style: 0x9000_0000, visible: true, width: 4, height: 2, ..Default::default() });
        let mut red = crate::win32::gfx::Surface::new(4, 2, 32);
        red.pixels.fill(0xFF_0000);
        ctx.shared.borrow_mut().gdi.surfaces.insert(shown, red);
        let _ = m.write_bytes(0x9000, &[0xAA; 8]);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "CreateSurfaceFromHwnd", &[u64::from(dcomp), 0x7777, 0x9000]), E_INVALIDARG);
        assert_eq!(get_ptr(&mut m, 0x9000), 0);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "CreateSurfaceFromHwnd", &[u64::from(dcomp), u64::from(shown), 0x9000]), S_OK);
        let surface = get_ptr(&mut m, 0x9000);
        // An IUnknown only.
        let _ = m.write_bytes(0x9010, &com::guid_bytes(com::IDCOMPOSITIONSURFACE));
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompSource, "QueryInterface", &[u64::from(surface), 0x9010, 0x9020]), E_NOINTERFACE);
        let root = target_and_root(&ctx, &mut m, dcomp, hwnd);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "SetContent", &[u64::from(root), u64::from(surface)]), S_OK);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        assert_eq!((window_pixel(&ctx, hwnd, 0, 0), window_pixel(&ctx, hwnd, 3, 1), window_pixel(&ctx, hwnd, 4, 0)), (0xFF0000, 0xFF0000, 0));
        // The window draws again: the next Commit shows it.
        ctx.shared.borrow_mut().gdi.surfaces.get_mut(&shown).unwrap().pixels.fill(0x00_00FF);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), 0xFF0000);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), 0x0000FF);
    }

    /// A target on the 8x4 window whose root shows a `width` x `height`
    /// swap chain of opaque green, presented; the root and the device.
    fn green_root(ctx: &ApiContext, m: &mut Sparse, width: u32, height: u32) -> (u32, u32, u32) {
        let (device, dcomp, hwnd) = window_and_device(ctx, m);
        let root = target_and_root(ctx, m, dcomp, hwnd);
        chain_desc(m, 0x8000, width, height);
        let factory = singleton(ctx, m, Kind::Factory);
        assert_eq!(invoke(ctx, m, Kind::Factory, "CreateSwapChainForComposition", &[u64::from(factory), u64::from(device), 0x8000, 0, 0x9020]), S_OK);
        let chain = get_ptr(m, 0x9020);
        assert_eq!(invoke(ctx, m, Kind::DcompVisual, "SetContent", &[u64::from(root), u64::from(chain)]), S_OK);
        fill_chain(ctx, chain, 0xFF00_FF00);
        assert_eq!(invoke(ctx, m, Kind::SwapChain, "Present", &[u64::from(chain), 0, 0]), S_OK);
        compose_due(ctx, m, true);
        (dcomp, root, hwnd)
    }

    /// The window as rows of 'G' (green) and '.' (anything else).
    fn window_rows(ctx: &ApiContext, hwnd: u32) -> Vec<String> {
        (0..4).map(|y| (0..8).map(|x| if window_pixel(ctx, hwnd, x, y) == 0x00FF00 { 'G' } else { '.' }).collect()).collect()
    }

    fn put_floats(m: &mut Sparse, at: u32, values: &[f32]) {
        for (i, v) in values.iter().enumerate() {
            let _ = m.write_bytes(at + 4 * i as u32, &v.to_le_bytes());
        }
    }

    /// #377: a visual's transform object, its matrix taken at each
    /// Commit, groups of them, and SetTransform(matrix) in its place.
    #[test]
    fn a_visual_shows_through_its_transform_object_as_the_object_is_at_commit() {
        let (ctx, mut m) = x64();
        let (dcomp, root, hwnd) = green_root(&ctx, &mut m, 2, 1);
        let call = |m: &mut Sparse, kind: Kind, method: &str, args: &[u64]| invoke(&ctx, m, kind, method, args);
        let make = |m: &mut Sparse, method: &str, at: u32| {
            assert_eq!(call(m, Kind::DcompDevice, method, &[u64::from(dcomp), u64::from(at)]), S_OK);
            get_ptr(m, at)
        };
        let commit = |m: &mut Sparse| assert_eq!(call(m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        let moved = make(&mut m, "CreateMatrixTransform", 0x9800);
        assert!(matches!(object(&ctx, moved), Some(Object::DcompTransform(Transform::Matrix(dcomp::IDENTITY)))));
        // It answers as a transform (what SetTransform takes) and an effect.
        for iid in [com::IDCOMPOSITIONTRANSFORM, com::IDCOMPOSITIONTRANSFORM3D, com::IDCOMPOSITIONEFFECT] {
            let _ = m.write_bytes(0x9A00, &com::guid_bytes(iid));
            assert_eq!(call(&mut m, Kind::DcompMatrix, "QueryInterface", &[u64::from(moved), 0x9A00, 0x9A10]), S_OK);
            assert_eq!(call(&mut m, Kind::DcompMatrix, "Release", &[u64::from(moved)]), 1);
        }
        put_floats(&mut m, 0x9900, &[1.0, 0.0, 0.0, 1.0, 3.0, 1.0]);
        assert_eq!(call(&mut m, Kind::DcompMatrix, "SetMatrix", &[u64::from(moved), 0x9900]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetTransformObject", &[u64::from(root), u64::from(moved)]), S_OK);
        commit(&mut m);
        assert_eq!(window_rows(&ctx, hwnd), ["........", "...GG...", "........", "........"]);
        // Changed after SetTransform: the next Commit shows the change.
        put_floats(&mut m, 0x9900, &[1.0, 0.0, 0.0, 1.0, 5.0, 2.0]);
        assert_eq!(call(&mut m, Kind::DcompMatrix, "SetMatrix", &[u64::from(moved), 0x9900]), S_OK);
        commit(&mut m);
        assert_eq!(window_rows(&ctx, hwnd), ["........", "........", ".....GG.", "........"]);

        // A group: `moved`, then twice as wide about (0, 0) with
        // SetMatrixElement (row 0, column 0; its value in XMM3, 0 here:
        // so set the matrix first and only check the element's bounds).
        let wider = make(&mut m, "CreateMatrixTransform", 0x9810);
        put_floats(&mut m, 0x9900, &[0.5, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(call(&mut m, Kind::DcompMatrix, "SetMatrix", &[u64::from(wider), 0x9900]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompMatrix, "SetMatrixElement", &[u64::from(wider), 3, 0]), E_INVALIDARG);
        assert_eq!(call(&mut m, Kind::DcompMatrix, "SetMatrixElement", &[u64::from(wider), 0, 2]), E_INVALIDARG);
        let _ = m.write_bytes(0x9A20, &[0xAA; 8]);
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateTransformGroup", &[u64::from(dcomp), 0x9A30, 0, 0x9A20]), E_INVALIDARG);
        assert_eq!(get_ptr(&mut m, 0x9A20), 0);
        let _ = m.write_u32(0x9A30, moved);
        let _ = m.write_u32(0x9A34, 0);
        let _ = m.write_u32(0x9A38, wider);
        let _ = m.write_u32(0x9A3C, 0);
        let group_args = [u64::from(dcomp), 0x9A30, 2, 0x9A20];
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateTransformGroup", &group_args), S_OK);
        let group = get_ptr(&mut m, 0x9A20);
        // Moved by (5, 2), then x halved: the 2x1 picture covers x 2.5
        // to 3.5, which holds the centre of pixel 2 only.
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetTransformObject", &[u64::from(root), u64::from(group)]), S_OK);
        commit(&mut m);
        assert_eq!(window_rows(&ctx, hwnd), ["........", "........", "..G.....", "........"]);
        // The program lets go of its references: the visual keeps the
        // group, the group its members.
        for t in [moved, wider] {
            assert_eq!(call(&mut m, Kind::DcompMatrix, "Release", &[u64::from(t)]), 1);
        }
        assert_eq!(call(&mut m, Kind::DcompTransformGroup, "Release", &[u64::from(group)]), 1);
        assert!(object(&ctx, moved).is_some());
        // SetTransform(matrix) takes the object's place, and lets it go.
        put_floats(&mut m, 0x9900, &[1.0, 0.0, 0.0, 1.0, 1.0, 0.0]);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetTransform", &[u64::from(root), 0x9900]), S_OK);
        assert!(object(&ctx, group).is_none() && object(&ctx, moved).is_none() && object(&ctx, wider).is_none());
        commit(&mut m);
        assert_eq!(window_rows(&ctx, hwnd), [".GG.....", "........", "........", "........"]);

        // A 3D transform, or anything not a transform, is not a visual's
        // transform; null takes the transform away.
        let deep = make(&mut m, "CreateTranslateTransform3D", 0x9820);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetTransformObject", &[u64::from(root), u64::from(deep)]), E_INVALIDARG);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetTransformObject", &[u64::from(root), u64::from(dcomp)]), E_INVALIDARG);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetTransformObject", &[u64::from(root), 0]), S_OK);
        commit(&mut m);
        assert_eq!(window_rows(&ctx, hwnd), ["GG......", "........", "........", "........"]);
        // A 2D group holds 2D transforms only; a 3D group either.
        let flat = make(&mut m, "CreateTranslateTransform", 0x9830);
        let _ = m.write_u32(0x9A30, flat);
        let _ = m.write_u32(0x9A38, deep);
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateTransformGroup", &group_args), E_INVALIDARG);
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateTransform3DGroup", &group_args), S_OK);
        let group = get_ptr(&mut m, 0x9A20);
        assert!(matches!(object(&ctx, group), Some(Object::DcompTransform(Transform::Group3D(ref members))) if *members == [flat, deep]));
        // A null out pointer for an effect group is refused (#378).
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateEffectGroup", &[u64::from(dcomp), 0]), E_POINTER);
    }

    /// A 32-bit process's context and memory: float arguments are on the
    /// stack, so they can be given here.
    fn x86() -> (ApiContext, Sparse) {
        (ApiContext::default(), Sparse::new(4))
    }

    fn f(v: f32) -> u64 {
        u64::from(v.to_bits())
    }

    /// #377: each transform object's float setters fill its properties
    /// in order; the animation overloads take animations only (#378).
    #[test]
    fn transform_setters_set_the_properties_their_names_say() {
        let (ctx, mut m) = x86();
        let dcomp = new_object(&ctx, &mut m, Object::DcompDevice { rendering: 0 });
        let cases: [(&str, Kind, &[(&str, f32)], Transform); 8] = [
            ("CreateTranslateTransform", Kind::DcompTranslate, &[("SetOffsetX", 1.0), ("SetOffsetY", 2.0)], Transform::Translate([1.0, 2.0])),
            ("CreateScaleTransform", Kind::DcompScale, &[("SetScaleY", 3.0), ("SetCenterX", 4.0)], Transform::Scale([1.0, 3.0, 4.0, 0.0])),
            ("CreateRotateTransform", Kind::DcompRotate, &[("SetAngle", 90.0), ("SetCenterY", 5.0)], Transform::Rotate([90.0, 0.0, 5.0])),
            ("CreateSkewTransform", Kind::DcompSkew, &[("SetAngleY", 10.0), ("SetCenterY", 1.0)], Transform::Skew([0.0, 10.0, 0.0, 1.0])),
            ("CreateTranslateTransform3D", Kind::DcompTranslate3D, &[("SetOffsetZ", 6.0)], Transform::Translate3D([0.0, 0.0, 6.0])),
            ("CreateScaleTransform3D", Kind::DcompScale3D, &[("SetScaleZ", 2.0), ("SetCenterZ", 7.0)], Transform::Scale3D([1.0, 1.0, 2.0, 0.0, 0.0, 7.0])),
            (
                "CreateRotateTransform3D",
                Kind::DcompRotate3D,
                &[("SetAngle", 45.0), ("SetAxisX", 1.0), ("SetAxisZ", 0.0), ("SetCenterX", 2.0)],
                Transform::Rotate3D([45.0, 1.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
            ),
            ("CreateMatrixTransform", Kind::DcompMatrix, &[], Transform::Matrix([1.0, 0.0, 9.0, 1.0, 0.0, 0.0])),
        ];
        for (create, kind, setters, want) in cases {
            assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, create, &[u64::from(dcomp), 0x9000]), S_OK, "{create}");
            let t = get_ptr(&mut m, 0x9000);
            assert_eq!(object(&ctx, t).map(|o| o.kind()), Some(kind));
            for (setter, value) in setters {
                assert_eq!(invoke(&ctx, &mut m, kind, setter, &[u64::from(t), f(*value)]), S_OK, "{setter}");
                // Not an animation (#378).
                assert_eq!(invoke(&ctx, &mut m, kind, &format!("{setter}Animation"), &[u64::from(t), 0x1234]), E_INVALIDARG);
            }
            if kind == Kind::DcompMatrix {
                // (row 1, column 0) = m21; its value third after `this`.
                assert_eq!(invoke(&ctx, &mut m, kind, "SetMatrixElement", &[u64::from(t), 1, 0, f(9.0)]), S_OK);
            }
            assert!(matches!(object(&ctx, t), Some(Object::DcompTransform(ref now)) if *now == want), "{create}: {:?}", object(&ctx, t));
        }
        // A 3D matrix: all sixteen, and any element of four by four.
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "CreateMatrixTransform3D", &[u64::from(dcomp), 0x9000]), S_OK);
        let t = get_ptr(&mut m, 0x9000);
        let values: Vec<f32> = (0..16).map(|i| i as f32).collect();
        put_floats(&mut m, 0x9100, &values);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompMatrix3D, "SetMatrix", &[u64::from(t), 0x9100]), S_OK);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompMatrix3D, "SetMatrixElement", &[u64::from(t), 3, 3, f(-1.0)]), S_OK);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompMatrix3D, "SetMatrixElement", &[u64::from(t), 4, 0, f(-1.0)]), E_INVALIDARG);
        let Some(Object::DcompTransform(Transform::Matrix3D(matrix))) = object(&ctx, t) else { panic!("a 3D matrix") };
        assert_eq!(matrix[..15], values[..15]);
        assert_eq!(matrix[15], -1.0);
        // A null out pointer is refused.
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "CreateScaleTransform", &[u64::from(dcomp), 0]), E_POINTER);
    }

    #[test]
    fn a_float_after_integers_is_in_its_positions_xmm_on_x64_and_s0_on_arm64() {
        // SetMatrixElement(row, column, value): XMM3 on x64 (this, row
        // and column take RCX, RDX, R8), S0 on ARM64, the stack on x86.
        assert_eq!(float_register(false, true, 3), Some(3));
        assert_eq!(float_register(false, true, 1), Some(1));
        assert_eq!(float_register(true, true, 3), Some(0));
        assert_eq!(float_register(false, false, 3), None);
    }

    /// #380: Firefox's rounded clips, set through the clip's setters and
    /// composed into the window.
    #[test]
    fn a_rectangle_clip_keeps_its_radii_and_the_window_shows_round_corners() {
        let (ctx, mut m) = x86();
        let (dcomp, root, hwnd) = green_root(&ctx, &mut m, 8, 4);
        let call = |m: &mut Sparse, kind: Kind, method: &str, args: &[u64]| invoke(&ctx, m, kind, method, args);
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateRectangleClip", &[u64::from(dcomp), 0x9800]), S_OK);
        let clip = get_ptr(&mut m, 0x9800);
        for (setter, value) in [("SetRight", 8.0), ("SetBottom", 4.0), ("SetLeft", 0.0), ("SetTop", 0.0)] {
            assert_eq!(call(&mut m, Kind::DcompClip, setter, &[u64::from(clip), f(value)]), S_OK);
        }
        // Each corner 2 by 2 but the bottom-right one, 6 wide and 2 high.
        for corner in ["TopLeft", "TopRight", "BottomLeft", "BottomRight"] {
            for axis in ["X", "Y"] {
                let value = if corner == "BottomRight" && axis == "X" { 6.0 } else { 2.0 };
                assert_eq!(call(&mut m, Kind::DcompClip, &format!("Set{corner}Radius{axis}"), &[u64::from(clip), f(value)]), S_OK);
                assert_eq!(call(&mut m, Kind::DcompClip, &format!("Set{corner}Radius{axis}Animation"), &[u64::from(clip), 0x1234]), E_INVALIDARG);
            }
        }
        let Some(Object::DcompClip(c)) = object(&ctx, clip) else { panic!("a clip") };
        assert_eq!(c, RectClip { rect: [0.0, 0.0, 8.0, 4.0], radii: [2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 6.0, 2.0] });
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetClipObject", &[u64::from(root), u64::from(clip)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        assert_eq!(window_rows(&ctx, hwnd), [".GGGGGG.", "GGGGGGGG", "GGGGGGGG", ".GGGGG.."]);
    }

    /// The window's pixel (x, y) and the window as rows ('G': full green).
    fn shown(ctx: &ApiContext, hwnd: u32) -> (u32, Vec<String>) {
        (window_pixel(ctx, hwnd, 0, 0), window_rows(ctx, hwnd))
    }

    /// Split a double into a 32-bit program's two stack slots.
    fn d(v: f64) -> [u64; 2] {
        let bits = v.to_bits();
        [bits & 0xFFFF_FFFF, bits >> 32]
    }

    /// #378: an effect group's opacity and 3D transform on the root,
    /// composite and opacity modes taken or refused, and the references
    /// the visual and the group keep (a 32-bit program: floats on the
    /// stack).
    #[test]
    fn an_effect_group_fades_and_moves_the_visual_it_is_set_on() {
        let (ctx, mut m) = x86();
        let (dcomp, root, hwnd) = green_root(&ctx, &mut m, 8, 4);
        let call = |m: &mut Sparse, kind: Kind, method: &str, args: &[u64]| invoke(&ctx, m, kind, method, args);
        let commit = |m: &mut Sparse| assert_eq!(call(m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        let _ = m.write_bytes(0x9800, &[0xAA; 4]);
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateEffectGroup", &[u64::from(dcomp), 0x9800]), S_OK);
        let group = get_ptr(&mut m, 0x9800);
        assert!(matches!(object(&ctx, group), Some(Object::DcompEffectGroup(g)) if g == EffectGroup::default()));
        for iid in [com::IDCOMPOSITIONEFFECT, com::IDCOMPOSITIONEFFECTGROUP] {
            let _ = m.write_bytes(0x9A00, &com::guid_bytes(iid));
            assert_eq!(call(&mut m, Kind::DcompEffectGroup, "QueryInterface", &[u64::from(group), 0x9A00, 0x9A10]), S_OK);
            assert_eq!(call(&mut m, Kind::DcompEffectGroup, "Release", &[u64::from(group)]), 1);
        }
        assert_eq!(call(&mut m, Kind::DcompEffectGroup, "SetOpacity", &[u64::from(group), f(0.5)]), S_OK);
        // Only an effect (a group or a transform) is a visual's effect.
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetEffect", &[u64::from(root), u64::from(dcomp)]), E_INVALIDARG);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetEffect", &[u64::from(root), u64::from(group)]), S_OK);
        commit(&mut m);
        // Opaque green at half: premultiplied, 0x80 green.
        assert_eq!(shown(&ctx, hwnd).0, 0x00_8000);
        // Its 3D transform: two to the right, at full opacity.
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateTranslateTransform3D", &[u64::from(dcomp), 0x9810]), S_OK);
        let moved = get_ptr(&mut m, 0x9810);
        assert_eq!(call(&mut m, Kind::DcompTranslate3D, "SetOffsetX", &[u64::from(moved), f(2.0)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompEffectGroup, "SetTransform3D", &[u64::from(group), u64::from(dcomp)]), E_INVALIDARG);
        assert_eq!(call(&mut m, Kind::DcompEffectGroup, "SetTransform3D", &[u64::from(group), u64::from(moved)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompEffectGroup, "SetOpacity", &[u64::from(group), f(1.0)]), S_OK);
        commit(&mut m);
        assert_eq!(shown(&ctx, hwnd).1, ["..GGGGGG"; 4]);
        // A transform object alone is an effect too.
        assert_eq!(call(&mut m, Kind::DcompTranslate3D, "SetOffsetY", &[u64::from(moved), f(3.0)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetEffect", &[u64::from(root), u64::from(moved)]), S_OK);
        commit(&mut m);
        assert_eq!(shown(&ctx, hwnd).1, ["........", "........", "........", "..GGGGGG"]);

        // Composite and opacity modes: the enums' values only.
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetCompositeMode", &[u64::from(root), 3]), E_INVALIDARG);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetCompositeMode", &[u64::from(root), u64::from(dcomp::MIN_BLEND)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetOpacityMode", &[u64::from(root), 2]), E_INVALIDARG);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetOpacityMode", &[u64::from(root), u64::from(dcomp::OPACITY_MULTIPLY)]), S_OK);
        assert!(matches!(object(&ctx, root), Some(Object::DcompVisual(v)) if v.composite == dcomp::MIN_BLEND && v.opacity_mode == dcomp::OPACITY_MULTIPLY));

        // The program lets go: the visual holds its effect, the group
        // its transform; a null effect lets them go.
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetEffect", &[u64::from(root), u64::from(group)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompEffectGroup, "Release", &[u64::from(group)]), 1);
        assert_eq!(call(&mut m, Kind::DcompTranslate3D, "Release", &[u64::from(moved)]), 1);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetEffect", &[u64::from(root), 0]), S_OK);
        assert!(object(&ctx, group).is_none() && object(&ctx, moved).is_none());
    }

    /// #378: an animation's segments as a 32-bit program passes them (a
    /// double in two slots), bound to an effect group's opacity, a
    /// visual's offset, a transform's and a clip's properties, and
    /// evaluated against the composition clock at each composition.
    #[test]
    fn animations_drive_the_properties_they_are_bound_to_at_each_composition() {
        let (ctx, mut m) = x86();
        let (dcomp, root, hwnd) = green_root(&ctx, &mut m, 2, 1);
        let call = |m: &mut Sparse, kind: Kind, method: &str, args: &[u64]| invoke(&ctx, m, kind, method, args);
        let commit = |m: &mut Sparse| assert_eq!(call(m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        let animation = |m: &mut Sparse| {
            assert_eq!(call(m, Kind::DcompDevice, "CreateAnimation", &[u64::from(dcomp), 0x9800]), S_OK);
            get_ptr(m, 0x9800)
        };
        let cubic = |m: &mut Sparse, a: u32, offset: f64, c: [f32; 4]| {
            let [lo, hi] = d(offset);
            call(m, Kind::DcompAnimation, "AddCubic", &[u64::from(a), lo, hi, f(c[0]), f(c[1]), f(c[2]), f(c[3])])
        };
        let end = |m: &mut Sparse, a: u32, offset: f64, value: f32| {
            let [lo, hi] = d(offset);
            call(m, Kind::DcompAnimation, "End", &[u64::from(a), lo, hi, f(value)])
        };
        let fade = animation(&mut m);
        let _ = m.write_bytes(0x9A00, &com::guid_bytes(com::IDCOMPOSITIONANIMATION));
        assert_eq!(call(&mut m, Kind::DcompAnimation, "QueryInterface", &[u64::from(fade), 0x9A00, 0x9A10]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompAnimation, "Release", &[u64::from(fade)]), 1);
        // A quarter for 1000 s from the Commit that starts it, then 1.
        assert_eq!(cubic(&mut m, fade, 0.0, [0.25, 0.0, 0.0, 0.0]), S_OK);
        assert_eq!(cubic(&mut m, fade, 0.0, [0.5, 0.0, 0.0, 0.0]), E_INVALIDARG, "not after the one before");
        assert_eq!(end(&mut m, fade, 1000.0, 1.0), S_OK);
        assert_eq!(cubic(&mut m, fade, 2000.0, [0.0; 4]), E_UNEXPECTED, "after the end");
        assert!(matches!(object(&ctx, fade), Some(Object::DcompAnimation(a)) if a.segments.len() == 1 && a.end == Some((1000.0, 1.0))));
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateEffectGroup", &[u64::from(dcomp), 0x9810]), S_OK);
        let group = get_ptr(&mut m, 0x9810);
        assert_eq!(call(&mut m, Kind::DcompEffectGroup, "SetOpacityAnimation", &[u64::from(group), u64::from(dcomp)]), E_INVALIDARG);
        assert_eq!(call(&mut m, Kind::DcompEffectGroup, "SetOpacityAnimation", &[u64::from(group), u64::from(fade)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetEffect", &[u64::from(root), u64::from(group)]), S_OK);
        // The function was copied when bound: changing the animation now
        // changes nothing until it is bound again.
        assert_eq!(call(&mut m, Kind::DcompAnimation, "Reset", &[u64::from(fade)]), S_OK);
        assert_eq!(cubic(&mut m, fade, 0.0, [0.0; 4]), S_OK);
        commit(&mut m);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), 0x00_4000);
        // An absolute begin time long past: the end value (1) holds.
        let later = animation(&mut m);
        assert_eq!(cubic(&mut m, later, 0.0, [0.25, 0.0, 0.0, 0.0]), S_OK);
        assert_eq!(end(&mut m, later, 1e-6, 1.0), S_OK);
        assert_eq!(call(&mut m, Kind::DcompAnimation, "SetAbsoluteBeginTime", &[u64::from(later), 0, 0]), E_UNEXPECTED);
        assert_eq!(call(&mut m, Kind::DcompAnimation, "Reset", &[u64::from(later)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompAnimation, "SetAbsoluteBeginTime", &[u64::from(later), 0, 0]), S_OK);
        assert_eq!(cubic(&mut m, later, 0.0, [0.25, 0.0, 0.0, 0.0]), S_OK);
        assert_eq!(end(&mut m, later, 1e-6, 1.0), S_OK);
        assert!(matches!(object(&ctx, later), Some(Object::DcompAnimation(a)) if a.begin == Some(0.0)));
        assert_eq!(call(&mut m, Kind::DcompEffectGroup, "SetOpacityAnimation", &[u64::from(group), u64::from(later)]), S_OK);
        commit(&mut m);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), 0x00_FF00);
        // One far in the future (a LARGE_INTEGER of ticks, two slots):
        // not begun, its first value.
        let ticks: u64 = 1 << 50;
        assert_eq!(call(&mut m, Kind::DcompAnimation, "Reset", &[u64::from(later)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompAnimation, "SetAbsoluteBeginTime", &[u64::from(later), ticks & 0xFFFF_FFFF, ticks >> 32]), S_OK);
        assert_eq!(cubic(&mut m, later, 0.0, [0.25, 0.0, 0.0, 0.0]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompEffectGroup, "SetOpacityAnimation", &[u64::from(group), u64::from(later)]), S_OK);
        commit(&mut m);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), 0x00_4000);
        // A value set takes the animation's place.
        assert_eq!(call(&mut m, Kind::DcompEffectGroup, "SetOpacity", &[u64::from(group), f(1.0)]), S_OK);
        commit(&mut m);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), 0x00_FF00);

        // The visual's OffsetX: 3 (a constant, from the Commit on).
        let three = animation(&mut m);
        assert_eq!(cubic(&mut m, three, 0.0, [3.0, 0.0, 0.0, 0.0]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetOffsetXAnimation", &[u64::from(root), u64::from(three)]), S_OK);
        commit(&mut m);
        assert_eq!(window_rows(&ctx, hwnd)[0], "...GG...");
        // A translate transform's OffsetY: 2, the same animation's value
        // less one... a second animation of its own.
        let two = animation(&mut m);
        assert_eq!(cubic(&mut m, two, 0.0, [2.0, 0.0, 0.0, 0.0]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateTranslateTransform", &[u64::from(dcomp), 0x9820]), S_OK);
        let down = get_ptr(&mut m, 0x9820);
        assert_eq!(call(&mut m, Kind::DcompTranslate, "SetOffsetYAnimation", &[u64::from(down), u64::from(two)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetTransformObject", &[u64::from(root), u64::from(down)]), S_OK);
        commit(&mut m);
        assert_eq!(window_rows(&ctx, hwnd), ["........", "........", "...GG...", "........"]);
        // A clip's Right: 1 (the clip is in the visual's own space).
        let one = animation(&mut m);
        assert_eq!(cubic(&mut m, one, 0.0, [1.0, 0.0, 0.0, 0.0]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompDevice, "CreateRectangleClip", &[u64::from(dcomp), 0x9830]), S_OK);
        let clip = get_ptr(&mut m, 0x9830);
        assert_eq!(call(&mut m, Kind::DcompClip, "SetRightAnimation", &[u64::from(clip), u64::from(one)]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetClipObject", &[u64::from(root), u64::from(clip)]), S_OK);
        commit(&mut m);
        assert_eq!(window_rows(&ctx, hwnd)[2], "...G....");
        // Setting the value ends the animation: OffsetX 0.
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetOffsetX", &[u64::from(root), f(0.0)]), S_OK);
        commit(&mut m);
        assert_eq!(window_rows(&ctx, hwnd)[2], "G.......");
        // An object's bindings go with it.
        assert_eq!(call(&mut m, Kind::DcompVisual, "SetClipObject", &[u64::from(root), 0]), S_OK);
        assert_eq!(call(&mut m, Kind::DcompClip, "Release", &[u64::from(clip)]), 0);
        assert!(!ctx.shared.borrow().ext.get::<State>().animated.keys().any(|(va, _)| *va == clip));
    }

    #[test]
    fn a_calls_floats_and_doubles_are_where_each_architecture_puts_them() {
        use Arg::*;
        use Place::*;
        // AddCubic(double, float x4): x86 the double in two slots; x64
        // XMM1-3 then the stack (a[4], a[5]); ARM64 V0-V4.
        let cubic = [F64, F32, F32, F32, F32];
        assert_eq!(places(false, false, &cubic), [Slots(1), Slot(3), Slot(4), Slot(5), Slot(6)]);
        assert_eq!(places(false, true, &cubic), [Register(1), Register(2), Register(3), Slot(4), Slot(5)]);
        assert_eq!(places(true, true, &cubic), [Register(0), Register(1), Register(2), Register(3), Register(4)]);
        // SetAbsoluteBeginTime(LARGE_INTEGER): two slots on x86, RDX, X1.
        assert_eq!(places(false, false, &[I64]), [Slots(1)]);
        assert_eq!(places(false, true, &[I64]), [Slot(1)]);
        assert_eq!(places(true, true, &[I64]), [Slot(1)]);
        // ARM64 counts integers and floats apart.
        assert_eq!(places(true, true, &[Int, F32, Int]), [Slot(1), Register(0), Slot(2)]);
    }

    /// 64-bit memory with float registers: an x64 or ARM64 caller's.
    struct Registers {
        memory: Sparse,
        xmm: [u64; 8],
        arm64: bool,
    }

    impl GuestMemory for Registers {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn is_arm64(&self) -> bool {
            self.arm64
        }
        fn xmm(&mut self, index: usize) -> u64 {
            self.xmm.get(index).copied().unwrap_or(0)
        }
    }

    /// #378: AddCubic and End from an x64 and an ARM64 program, their
    /// doubles and floats in registers (and on the stack past the
    /// fourth argument on x64).
    #[test]
    fn x64_and_arm64_programs_pass_an_animations_segments_in_registers() {
        for arm64 in [false, true] {
            let ctx = ApiContext::default();
            let mut m = Registers { memory: Sparse::new(8), xmm: [0; 8], arm64 };
            let dcomp = new_object(&ctx, &mut m, Object::DcompDevice { rendering: 0 });
            assert_eq!(invoke_on(&ctx, &mut m, Kind::DcompDevice, "CreateAnimation", &[u64::from(dcomp), 0x9000]), S_OK);
            let a = get_ptr(&mut m, 0x9000);
            let f32s = |v: f32| u64::from(v.to_bits());
            // AddCubic(1.5, 1, 2, 3, 4)
            if arm64 {
                m.xmm[..5].copy_from_slice(&[1.5f64.to_bits(), f32s(1.0), f32s(2.0), f32s(3.0), f32s(4.0)]);
                assert_eq!(invoke_on(&ctx, &mut m, Kind::DcompAnimation, "AddCubic", &[u64::from(a)]), S_OK);
            } else {
                m.xmm[1..4].copy_from_slice(&[1.5f64.to_bits(), f32s(1.0), f32s(2.0)]);
                assert_eq!(invoke_on(&ctx, &mut m, Kind::DcompAnimation, "AddCubic", &[u64::from(a), 0, 0, 0, f32s(3.0), f32s(4.0)]), S_OK);
            }
            // End(2.5, 9)
            if arm64 {
                m.xmm[..2].copy_from_slice(&[2.5f64.to_bits(), f32s(9.0)]);
            } else {
                m.xmm[1..3].copy_from_slice(&[2.5f64.to_bits(), f32s(9.0)]);
            }
            assert_eq!(invoke_on(&ctx, &mut m, Kind::DcompAnimation, "End", &[u64::from(a)]), S_OK);
            let Some(Object::DcompAnimation(function)) = object(&ctx, a) else { panic!("an animation") };
            assert_eq!(function.segments, [(1.5, Segment::Cubic([1.0, 2.0, 3.0, 4.0]))], "arm64 {arm64}");
            assert_eq!(function.end, Some((2.5, 9.0)));
            // SetAbsoluteBeginTime: an integer register.
            assert_eq!(invoke_on(&ctx, &mut m, Kind::DcompAnimation, "Reset", &[u64::from(a)]), S_OK);
            assert_eq!(invoke_on(&ctx, &mut m, Kind::DcompAnimation, "SetAbsoluteBeginTime", &[u64::from(a), 3_000_000]), S_OK);
            assert!(matches!(object(&ctx, a), Some(Object::DcompAnimation(f)) if f.begin == Some(3.0)));
        }
    }

    fn invoke_on(ctx: &ApiContext, m: &mut dyn GuestMemory, kind: Kind, method: &str, args: &[u64]) -> u64 {
        let outcome = super::super::call(ctx, m, &format!("{}{method}", com::prefix(kind)), args).unwrap();
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    /// Present on a composition swap chain returns before the frame is
    /// composed, as with DWM (Firefox times its video swap chain's
    /// Present and turns the overlay off at 2 ms, #391): the Commit, the
    /// vertical blank or a call a frame later composes it.
    #[test]
    fn a_composition_present_leaves_composing_to_commit_or_the_next_frame() {
        let (ctx, mut m) = x64();
        let (device, dcomp, hwnd) = window_and_device(&ctx, &mut m);
        let root = target_and_root(&ctx, &mut m, dcomp, hwnd);
        chain_desc(&mut m, 0x8000, 4, 2);
        let factory = singleton(&ctx, &mut m, Kind::Factory);
        assert_eq!(invoke(&ctx, &mut m, Kind::Factory, "CreateSwapChainForComposition", &[u64::from(factory), u64::from(device), 0x8000, 0, 0x9020]), S_OK);
        let chain = get_ptr(&mut m, 0x9020);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "SetContent", &[u64::from(root), u64::from(chain)]), S_OK);
        let before = window_pixel(&ctx, hwnd, 0, 0);
        assert_ne!(before, 0x00FF00);
        let present = |m: &mut Sparse, colour: u32| {
            fill_chain(&ctx, chain, colour);
            assert_eq!(invoke(&ctx, m, Kind::SwapChain, "Present", &[u64::from(chain), 0, 0]), S_OK);
        };
        // Committed: shown.
        present(&mut m, 0xFF00_FF00);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), before);
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, "Commit", &[u64::from(dcomp)]), S_OK);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), 0x00FF00);
        // Not committed: a call within the frame leaves it, one after it
        // composes it.
        present(&mut m, 0xFFFF_0000);
        compose_due(&ctx, &mut m, false);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), 0x00FF00);
        ::std::thread::sleep(::std::time::Duration::from_millis(20));
        assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, "SetOffsetX", &[u64::from(root), 0]), S_OK);
        assert_eq!(window_pixel(&ctx, hwnd, 0, 0), 0xFF0000);
        assert!(ctx.shared.borrow().ext.get::<State>().pending.is_empty());
    }
}
