//! Direct3D 11's video interfaces (#391): ID3D11VideoDevice (the
//! device's video side), ID3D11VideoContext (the immediate context's),
//! the video processor enumerator, the processor, and its input and
//! output views. There is no video decoder and no content protection:
//! the device reports no decoder profiles, so a program decodes on the
//! CPU. VideoProcessorBlt converts and scales on the CPU
//! (`video::blt`).
//!
//! Firefox's GPU process asks its compositor device for
//! ID3D11VideoDevice and its context for ID3D11VideoContext before it
//! turns on its DirectComposition video overlay (DCLayerTree): without
//! them a video is drawn by WebRender like any image. With them,
//! DCSurfaceVideo makes a swap chain for a composition surface handle
//! and fills it each frame with VideoProcessorBlt from the decoded
//! NV12 texture.

use super::super::video::{self as pixels, ColorSpace, Rect};
use super::composition::{arguments, Arg};
use super::*;

/// D3D11_VIDEO_PROCESSOR_CAPS: no filters, 8 streams.
/// DeviceCaps: RGB range conversion, YCbCr matrix conversion, nominal
/// range.
const DEVICE_CAPS: u32 = 0x4 | 0x8 | 0x10;
/// FeatureCaps: alpha fill, rotation, stream alpha, mirror, shader
/// usage.
const FEATURE_CAPS: u32 = 0x1 | 0x40 | 0x80 | 0x200 | 0x400;
const MAX_STREAMS: u32 = 8;
/// D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT, _OUTPUT.
const FORMAT_INPUT: u32 = 1;
const FORMAT_OUTPUT: u32 = 2;

/// A video processor's description (D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
/// ten UINTs) and what was set on it, as the Get methods hand back.
#[derive(Clone, Debug)]
pub(super) struct Processor {
    content: [u32; 10],
    target: Option<[i32; 4]>,
    /// (YCbCr, colour): D3D11_VIDEO_COLOR.
    background: (bool, [f32; 4]),
    /// D3D11_VIDEO_PROCESSOR_COLOR_SPACE's bits, and the DXGI colour
    /// space set over them with SetOutputColorSpace1.
    space: u32,
    space1: Option<u32>,
    /// (mode, stream)
    alpha_fill: (u32, u32),
    constriction: (bool, u64),
    stereo: bool,
    shader_usage: bool,
    hdr: (u32, Vec<u8>),
    streams: Vec<StreamState>,
}

#[derive(Clone, Debug)]
struct StreamState {
    frame_format: u32,
    space: u32,
    space1: Option<u32>,
    /// (rate, repeat frame, custom rate)
    rate: (u32, bool, [u32; 2]),
    source: Option<[i32; 4]>,
    dest: Option<[i32; 4]>,
    alpha: (bool, f32),
    palette: Vec<u32>,
    aspect: (bool, [u32; 4]),
    luma_key: (bool, u32, u32),
    stereo: [u32; 7],
    auto_processing: bool,
    filters: [(bool, u32); 7],
    rotation: (bool, u32),
    mirror: (bool, bool, bool),
    hdr: (u32, Vec<u8>),
}

impl Default for StreamState {
    fn default() -> Self {
        StreamState {
            frame_format: 0,
            space: 0,
            space1: None,
            rate: (0, false, [0, 0]),
            source: None,
            dest: None,
            alpha: (false, 1.0),
            palette: Vec::new(),
            aspect: (false, [1, 1, 1, 1]),
            luma_key: (false, 0, 0),
            stereo: [0; 7],
            // Windows turns a stream's automatic processing on.
            auto_processing: true,
            filters: [(false, 0); 7],
            rotation: (false, 0),
            mirror: (false, false, false),
            hdr: (0, Vec::new()),
        }
    }
}

impl Processor {
    fn new(content: [u32; 10]) -> Self {
        Processor {
            content,
            target: None,
            background: (false, [0.0, 0.0, 0.0, 1.0]),
            space: 0,
            space1: None,
            alpha_fill: (0, 0),
            constriction: (false, 0),
            stereo: false,
            shader_usage: false,
            hdr: (0, Vec::new()),
            streams: vec![StreamState::default(); MAX_STREAMS as usize],
        }
    }

    fn output_space(&self) -> ColorSpace {
        self.space1.and_then(ColorSpace::from_dxgi).unwrap_or_else(|| ColorSpace::from_legacy(self.space))
    }

    /// The settings `video::blt` takes for the output.
    fn output(&self) -> pixels::Output {
        let space = self.output_space();
        let (ycbcr, [a, b, c, alpha]) = self.background;
        let background = if ycbcr {
            let code = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
            let [r, g, b] = pixels::to_rgb(code(a), code(b), code(c), 8, space);
            [r, g, b, f64::from(alpha)]
        } else {
            [f64::from(a), f64::from(b), f64::from(c), f64::from(alpha)]
        };
        pixels::Output { target: self.target.map(rect), background, color_space: space, alpha_fill: self.alpha_fill.0 }
    }

    /// The settings `video::blt` takes for stream `index`.
    fn stream(&self, index: usize) -> pixels::Stream {
        let s = &self.streams[index];
        let (mirrored, horizontal, vertical) = s.mirror;
        pixels::Stream {
            source: s.source.map(rect),
            dest: s.dest.map(rect),
            color_space: s.space1.and_then(ColorSpace::from_dxgi).unwrap_or_else(|| ColorSpace::from_legacy(s.space)),
            rotation: if s.rotation.0 { s.rotation.1 } else { 0 },
            flip_horizontal: mirrored && horizontal,
            flip_vertical: mirrored && vertical,
            alpha: if s.alpha.0 { f64::from(s.alpha.1) } else { 1.0 },
        }
    }
}

fn rect(r: [i32; 4]) -> Rect {
    Rect::new(r[0], r[1], r[2], r[3])
}

/// A video processor input or output view: the texture object it views
/// (holding a reference), its description (16 bytes) and the
/// subresource it reads or writes.
#[derive(Clone, Debug)]
pub(super) struct VideoView {
    pub kind: Kind,
    pub resource: u32,
    desc: [u32; 4],
    mip: u32,
    slice: u32,
}

/// The video side of `device` (ID3D11VideoDevice) or of the context
/// `context` (ID3D11VideoContext): one object each, kept with it.
pub(super) fn side(ctx: &ApiContext, memory: &mut dyn GuestMemory, of: u32, device: bool) -> u32 {
    let found = ctx
        .shared
        .borrow()
        .ext
        .get::<State>()
        .objects
        .iter()
        .find(|(_, (o, _))| match o {
            Object::VideoDevice { device: d } => device && *d == of,
            Object::VideoContext { context } => !device && *context == of,
            _ => false,
        })
        .map(|(va, _)| *va);
    match found {
        Some(va) => {
            add_ref(ctx, va);
            va
        }
        None => {
            let object = if device { Object::VideoDevice { device: of } } else { Object::VideoContext { context: of } };
            making(ctx, if device { Some(of) } else { owner(ctx, of) }, || new_object(ctx, memory, object))
        }
    }
}

// The structures and outs here are at whole addresses: a 64-bit
// program's may be above 4 GiB with a low half of 0 (#2028).

fn u32s<const N: usize>(memory: &mut dyn GuestMemory, at: u64) -> [u32; N] {
    let mut out = [0; N];
    for (i, v) in out.iter_mut().enumerate() {
        *v = memory.read_u32_at(at + 4 * i as u64).unwrap_or(0);
    }
    out
}

fn put_u32s(memory: &mut dyn GuestMemory, at: u64, values: &[u32]) {
    if at != 0 {
        for (i, v) in values.iter().enumerate() {
            let _ = memory.write_u32_at(at + 4 * i as u64, *v);
        }
    }
}

fn put_u32(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    put_u32s(memory, at, &[value]);
}

fn with_processor<R>(ctx: &ApiContext, va: u32, f: impl FnOnce(&mut Processor) -> R) -> Option<R> {
    match ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&va) {
        Some((Object::VideoProcessor(p), _)) => Some(f(p)),
        _ => None,
    }
}

fn processor(ctx: &ApiContext, va: u32) -> Option<Processor> {
    match object(ctx, va)? {
        Object::VideoProcessor(p) => Some(*p),
        _ => None,
    }
}

/// The format of a texture object's texture.
fn texture_format(ctx: &ApiContext, va: u32) -> Option<(u32, Kind)> {
    let Object::Resource { id, kind, .. } = object(ctx, va)? else { return None };
    let shared = ctx.shared.borrow();
    shared.ext.get::<State>().resources.get(&id).and_then(Resource::texture).map(|t| (t.format, kind))
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, method: &str, this: u32, a: &[u64]) -> u64 {
    match kind {
        Kind::VideoDevice => device_call(ctx, memory, method, this, a),
        Kind::VideoContext => context_call(ctx, memory, method, this, a),
        _ => child_call(ctx, memory, method, this, a),
    }
}

fn device_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let Some(Object::VideoDevice { device }) = object(ctx, this) else { return E_INVALIDARG };
    let made = |memory: &mut dyn GuestMemory, object: Object, out: u64| {
        let va = making(ctx, Some(device), || new_object(ctx, memory, object));
        put_ptr_at(memory, out, va);
        S_OK
    };
    match method {
        // (desc, &enumerator)
        "CreateVideoProcessorEnumerator" => {
            let content: [u32; 10] = u32s(memory, w(1));
            // InputWidth, InputHeight, OutputWidth, OutputHeight.
            if w(1) == 0 || content[3] == 0 || content[4] == 0 || content[7] == 0 || content[8] == 0 {
                put_ptr_at(memory, w(2), 0);
                return E_INVALIDARG;
            }
            made(memory, Object::VideoEnumerator(content), w(2))
        }
        // (enumerator, rate conversion index, &processor)
        "CreateVideoProcessor" => {
            let Some(Object::VideoEnumerator(content)) = object(ctx, p(1)) else {
                put_ptr_at(memory, w(3), 0);
                return E_INVALIDARG;
            };
            if p(2) != 0 {
                put_ptr_at(memory, w(3), 0);
                return E_INVALIDARG;
            }
            made(memory, Object::VideoProcessor(Box::new(Processor::new(content))), w(3))
        }
        // (texture, enumerator, desc, &view)
        "CreateVideoProcessorInputView" | "CreateVideoProcessorOutputView" => {
            let input = method == "CreateVideoProcessorInputView";
            let out = w(4);
            let desc: [u32; 4] = if w(3) == 0 { [0; 4] } else { u32s(memory, w(3)) };
            let usable = texture_format(ctx, p(1)).is_some_and(|(format, kind)| kind == Kind::Texture2D && pixels::supported(format));
            // An input view: FourCC, TEXTURE2D (1), mip, array slice; an
            // output view: TEXTURE2D (1) with its mip, or TEXTURE2DARRAY
            // (2) with mip, first slice and count.
            let (dimension, mip, slice) = if input { (desc[1], desc[2], desc[3]) } else { (desc[0], desc[1], if desc[0] == 2 { desc[2] } else { 0 }) };
            let dimension_ok = dimension == 1 || (!input && dimension == 2);
            if w(3) == 0 || !usable || !dimension_ok || !matches!(object(ctx, p(2)), Some(Object::VideoEnumerator(_))) {
                if trace() {
                    eprintln!("[d3d] VideoDevice.{method}: refused ({:?}, {desc:?})", texture_format(ctx, p(1)));
                }
                put_ptr_at(memory, out, 0);
                return E_INVALIDARG;
            }
            add_ref(ctx, p(1));
            let kind = if input { Kind::VideoProcessorInputView } else { Kind::VideoProcessorOutputView };
            made(memory, Object::VideoView(VideoView { kind, resource: p(1), desc, mip, slice }), out)
        }
        // No decoder profiles: programs decode on the CPU.
        "GetVideoDecoderProfileCount" => 0,
        "GetVideoDecoderProfile" => E_INVALIDARG,
        // (profile, format, &supported)
        "CheckVideoDecoderFormat" => {
            put_u32(memory, w(3), 0);
            E_INVALIDARG
        }
        // (desc, &count)
        "GetVideoDecoderConfigCount" => {
            put_u32(memory, w(2), 0);
            E_INVALIDARG
        }
        "CreateVideoDecoder" | "CreateVideoDecoderOutputView" => {
            put_ptr_at(memory, w(3), 0);
            E_INVALIDARG
        }
        "CreateAuthenticatedChannel" => {
            put_ptr_at(memory, w(2), 0);
            E_NOTIMPL
        }
        "CreateCryptoSession" => {
            put_ptr_at(memory, w(4), 0);
            E_NOTIMPL
        }
        _ => {
            if trace() {
                eprintln!("[d3d] VideoDevice.{method}: not implemented");
            }
            E_INVALIDARG
        }
    }
}

/// The video processor's caps, rate conversion caps, format support
/// and the rest of an enumerator's or processor's methods; a view's.
fn child_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let Some(object) = object(ctx, this) else { return E_INVALIDARG };
    match (method, &object) {
        ("GetDevice", _) => {
            let device = owner(ctx, this);
            give_at(ctx, memory, w(1), device.unwrap_or(0));
            0
        }
        ("GetResource", Object::VideoView(v)) => {
            give_at(ctx, memory, w(1), v.resource);
            0
        }
        ("GetDesc", Object::VideoView(v)) => {
            put_u32s(memory, w(1), &v.desc);
            0
        }
        ("GetVideoProcessorContentDesc", Object::VideoEnumerator(content)) => {
            put_u32s(memory, w(1), content);
            S_OK
        }
        ("GetContentDesc", Object::VideoProcessor(processor)) => {
            put_u32s(memory, w(1), &processor.content);
            0
        }
        // D3D11_VIDEO_PROCESSOR_CAPS: DeviceCaps, FeatureCaps,
        // FilterCaps, InputFormatCaps, AutoStreamCaps, StereoCaps,
        // RateConversionCapsCount, MaxInputStreams, MaxStreamStates.
        ("GetVideoProcessorCaps", _) => {
            put_u32s(memory, w(1), &[DEVICE_CAPS, FEATURE_CAPS, 0, 0, 0, 0, 1, MAX_STREAMS, MAX_STREAMS]);
            S_OK
        }
        // D3D11_VIDEO_PROCESSOR_RATE_CONVERSION_CAPS: no past or future
        // frames, bob deinterlacing, no telecine, no custom rates.
        ("GetVideoProcessorRateConversionCaps", _) => {
            if p(1) != 0 {
                return E_INVALIDARG;
            }
            put_u32s(memory, w(2), &[0, 0, 2, 0, 0]);
            S_OK
        }
        ("GetRateConversionCaps", _) => {
            put_u32s(memory, w(1), &[0, 0, 2, 0, 0]);
            0
        }
        // (format, &D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT)
        ("CheckVideoProcessorFormat", _) => {
            let flags = if pixels::supported(p(1)) { FORMAT_INPUT | FORMAT_OUTPUT } else { 0 };
            put_u32(memory, w(2), flags);
            S_OK
        }
        // (input format, input space, output format, output space,
        // &supported)
        ("CheckVideoProcessorFormatConversion", _) => {
            let known = |space: u32| ColorSpace::from_dxgi(space).is_some();
            let ok = pixels::supported(p(1)) && pixels::supported(p(3)) && known(p(2)) && known(p(4));
            put_u32(memory, w(5), u32::from(ok));
            S_OK
        }
        // No custom rates, no filters.
        ("GetVideoProcessorCustomRate" | "GetVideoProcessorFilterRange", _) => E_INVALIDARG,
        _ => {
            if trace() {
                eprintln!("[d3d] {:?}.{method}: not implemented", object.kind());
            }
            E_NOTIMPL
        }
    }
}

fn read_rect(memory: &mut dyn GuestMemory, at: u64) -> [i32; 4] {
    u32s::<4>(memory, at).map(|v| v as i32)
}

fn put_rect(memory: &mut dyn GuestMemory, at: u64, r: Option<[i32; 4]>) {
    put_u32s(memory, at, &r.unwrap_or([0; 4]).map(|v| v as u32));
}

fn floats_at(memory: &mut dyn GuestMemory, at: u64) -> [f32; 4] {
    u32s::<4>(memory, at).map(f32::from_bits)
}

fn context_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    if method == "GetDevice" {
        let Some(Object::VideoContext { context }) = object(ctx, this) else { return 0 };
        let device = match object(ctx, context) {
            Some(Object::Context { device }) => device,
            _ => 0,
        };
        give_at(ctx, memory, w(1), device);
        return 0;
    }
    if method == "VideoProcessorBlt" {
        return blt(ctx, memory, p(1), p(2), p(4), w(5));
    }
    let Some(name) = method.strip_prefix("VideoProcessor") else {
        // The decoder's and content protection's: there are none.
        if trace() {
            eprintln!("[d3d] VideoContext.{method}: no decoder or crypto session");
        }
        return E_INVALIDARG;
    };
    let proc = p(1);
    let Some(state) = processor(ctx, proc) else { return E_INVALIDARG };
    // A stream method's stream index.
    let stream = p(2) as usize;
    if name.contains("Stream") && stream >= state.streams.len() {
        return E_INVALIDARG;
    }
    let s = state.streams.get(stream).cloned().unwrap_or_default();
    let set = |f: &mut dyn FnMut(&mut Processor)| {
        with_processor(ctx, proc, |p| f(p));
        0
    };
    match name {
        // (processor, BOOL, RECT*)
        "SetOutputTargetRect" => {
            let r = (p(2) != 0).then(|| read_rect(memory, w(3)));
            set(&mut |pr| pr.target = r)
        }
        "GetOutputTargetRect" => {
            put_u32(memory, w(2), u32::from(state.target.is_some()));
            put_rect(memory, w(3), state.target);
            0
        }
        // (processor, YCbCr, D3D11_VIDEO_COLOR*)
        "SetOutputBackgroundColor" => {
            let colour = (p(2) != 0, floats_at(memory, w(3)));
            set(&mut |pr| pr.background = colour)
        }
        "GetOutputBackgroundColor" => {
            put_u32(memory, w(2), u32::from(state.background.0));
            put_u32s(memory, w(3), &state.background.1.map(f32::to_bits));
            0
        }
        "SetOutputColorSpace" => {
            let [bits] = u32s(memory, w(2));
            set(&mut |pr| {
                pr.space = bits;
                pr.space1 = None;
            })
        }
        "GetOutputColorSpace" => {
            put_u32(memory, w(2), state.space);
            0
        }
        "SetOutputColorSpace1" => {
            let space = p(2);
            set(&mut |pr| pr.space1 = Some(space))
        }
        "GetOutputColorSpace1" => {
            put_u32(memory, w(2), state.space1.unwrap_or(0));
            0
        }
        "SetOutputAlphaFillMode" => {
            let fill = (p(2), p(3));
            set(&mut |pr| pr.alpha_fill = fill)
        }
        "GetOutputAlphaFillMode" => {
            put_u32s(memory, w(2), &[state.alpha_fill.0]);
            put_u32s(memory, w(3), &[state.alpha_fill.1]);
            0
        }
        // (processor, BOOL, SIZE): a SIZE by value, one register on x64,
        // two slots for a 32-bit caller.
        "SetOutputConstriction" => {
            let size = if ptr(memory) == 8 { a.get(3).copied().unwrap_or(0) } else { u64::from(p(3)) | (u64::from(p(4)) << 32) };
            let enabled = p(2) != 0;
            set(&mut |pr| pr.constriction = (enabled, size))
        }
        "GetOutputConstriction" => {
            put_u32(memory, w(2), u32::from(state.constriction.0));
            put_u32s(memory, w(3), &[state.constriction.1 as u32, (state.constriction.1 >> 32) as u32]);
            0
        }
        "SetOutputStereoMode" => {
            let on = p(2) != 0;
            set(&mut |pr| pr.stereo = on)
        }
        "GetOutputStereoMode" => {
            put_u32(memory, w(2), u32::from(state.stereo));
            0
        }
        "SetOutputShaderUsage" => {
            let on = p(2) != 0;
            set(&mut |pr| pr.shader_usage = on)
        }
        "GetOutputShaderUsage" => {
            put_u32(memory, w(2), u32::from(state.shader_usage));
            0
        }
        // (processor, type, size, data)
        "SetOutputHDRMetaData" => {
            let data = bytes_at(memory, w(4), p(3).min(4096) as usize);
            let kind = p(2);
            set(&mut |pr| pr.hdr = (kind, data.clone()))
        }
        "GetOutputHDRMetaData" => {
            put_u32(memory, w(2), state.hdr.0);
            if w(4) != 0 {
                let n = (p(3) as usize).min(state.hdr.1.len());
                let _ = memory.write_bytes_at(w(4), &state.hdr.1[..n]);
            }
            0
        }
        // No driver extensions.
        "SetOutputExtension" | "GetOutputExtension" | "SetStreamExtension" | "GetStreamExtension" => E_INVALIDARG,
        "GetBehaviorHints" => {
            put_u32(memory, w(7), 0);
            S_OK
        }
        _ => stream_call(ctx, memory, name, proc, stream, &s, a),
    }
}

/// VideoProcessorSetStream* and GetStream*: (processor, stream, ...).
fn stream_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, proc: u32, stream: usize, s: &StreamState, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let set = |f: &mut dyn FnMut(&mut StreamState)| {
        with_processor(ctx, proc, |pr| f(&mut pr.streams[stream]));
        0
    };
    match name {
        "SetStreamFrameFormat" => {
            let v = p(3);
            set(&mut |s| s.frame_format = v)
        }
        "GetStreamFrameFormat" => {
            put_u32(memory, w(3), s.frame_format);
            0
        }
        "SetStreamColorSpace" => {
            let [bits] = u32s(memory, w(3));
            set(&mut |s| {
                s.space = bits;
                s.space1 = None;
            })
        }
        "GetStreamColorSpace" => {
            put_u32(memory, w(3), s.space);
            0
        }
        "SetStreamColorSpace1" => {
            let space = p(3);
            set(&mut |s| s.space1 = Some(space))
        }
        "GetStreamColorSpace1" => {
            put_u32(memory, w(3), s.space1.unwrap_or(0));
            0
        }
        // (processor, stream, rate, repeat, DXGI_RATIONAL*)
        "SetStreamOutputRate" => {
            let custom = if w(5) == 0 { [0, 0] } else { u32s(memory, w(5)) };
            let rate = (p(3), p(4) != 0, custom);
            set(&mut |s| s.rate = rate)
        }
        "GetStreamOutputRate" => {
            put_u32(memory, w(3), s.rate.0);
            put_u32(memory, w(4), u32::from(s.rate.1));
            put_u32s(memory, w(5), &s.rate.2);
            0
        }
        "SetStreamSourceRect" | "SetStreamDestRect" => {
            let r = (p(3) != 0).then(|| read_rect(memory, w(4)));
            let source = name == "SetStreamSourceRect";
            set(&mut |s| if source { s.source = r } else { s.dest = r })
        }
        "GetStreamSourceRect" | "GetStreamDestRect" => {
            let r = if name == "GetStreamSourceRect" { s.source } else { s.dest };
            put_u32(memory, w(3), u32::from(r.is_some()));
            put_rect(memory, w(4), r);
            0
        }
        // (processor, stream, BOOL, FLOAT)
        "SetStreamAlpha" => {
            let args = arguments(memory, a, &[Arg::Int, Arg::Int, Arg::Int, Arg::F32]);
            let alpha = (args[2] != 0, f32::from_bits(args[3] as u32));
            set(&mut |s| s.alpha = alpha)
        }
        "GetStreamAlpha" => {
            put_u32(memory, w(3), u32::from(s.alpha.0));
            put_u32(memory, w(4), s.alpha.1.to_bits());
            0
        }
        // (processor, stream, count, entries)
        "SetStreamPalette" => {
            let entries: Vec<u32> = (0..p(3).min(256)).map(|i| u32s::<1>(memory, w(4) + 4 * u64::from(i))[0]).collect();
            set(&mut |s| s.palette = entries.clone())
        }
        "GetStreamPalette" => {
            let n = (p(3) as usize).min(256);
            let mut entries = s.palette.clone();
            entries.resize(n, 0);
            put_u32s(memory, w(4), &entries);
            0
        }
        // (processor, stream, BOOL, source DXGI_RATIONAL*, dest DXGI_RATIONAL*)
        "SetStreamPixelAspectRatio" => {
            let (from, to): ([u32; 2], [u32; 2]) = (u32s(memory, w(4)), u32s(memory, w(5)));
            let aspect = (p(3) != 0, [from[0], from[1], to[0], to[1]]);
            set(&mut |s| s.aspect = aspect)
        }
        "GetStreamPixelAspectRatio" => {
            put_u32(memory, w(3), u32::from(s.aspect.0));
            put_u32s(memory, w(4), &s.aspect.1[..2]);
            put_u32s(memory, w(5), &s.aspect.1[2..]);
            0
        }
        // (processor, stream, BOOL, FLOAT lower, FLOAT upper)
        "SetStreamLumaKey" => {
            let args = arguments(memory, a, &[Arg::Int, Arg::Int, Arg::Int, Arg::F32, Arg::F32]);
            let key = (args[2] != 0, args[3] as u32, args[4] as u32);
            set(&mut |s| s.luma_key = key)
        }
        "GetStreamLumaKey" => {
            put_u32(memory, w(3), u32::from(s.luma_key.0));
            put_u32(memory, w(4), s.luma_key.1);
            put_u32(memory, w(5), s.luma_key.2);
            0
        }
        // (processor, stream, BOOL, format, left view frame 0, base view
        // frame 0, flip mode, mono offset)
        "SetStreamStereoFormat" => {
            let values = [p(3), p(4), p(5), p(6), p(7), p(8), 0];
            set(&mut |s| s.stereo = values)
        }
        "GetStreamStereoFormat" => {
            for i in 0..6 {
                put_u32(memory, w(3 + i), s.stereo[i]);
            }
            0
        }
        "SetStreamAutoProcessingMode" => {
            let on = p(3) != 0;
            set(&mut |s| s.auto_processing = on)
        }
        "GetStreamAutoProcessingMode" => {
            put_u32(memory, w(3), u32::from(s.auto_processing));
            0
        }
        // (processor, stream, filter, BOOL, level): the processor has no
        // filters.
        "SetStreamFilter" => {
            if p(4) != 0 {
                return 0;
            }
            let filter = p(3) as usize;
            if filter < 7 {
                set(&mut |s| s.filters[filter] = (false, p(5)));
            }
            0
        }
        "GetStreamFilter" => {
            let (on, level) = s.filters.get(p(3) as usize).copied().unwrap_or((false, 0));
            put_u32(memory, w(4), u32::from(on));
            put_u32(memory, w(5), level);
            0
        }
        // (processor, stream, BOOL, D3D11_VIDEO_PROCESSOR_ROTATION)
        "SetStreamRotation" => {
            let rotation = (p(3) != 0, p(4) & 3);
            set(&mut |s| s.rotation = rotation)
        }
        "GetStreamRotation" => {
            put_u32(memory, w(3), u32::from(s.rotation.0));
            put_u32(memory, w(4), s.rotation.1);
            0
        }
        // (processor, stream, BOOL, flip horizontal, flip vertical)
        "SetStreamMirror" => {
            let mirror = (p(3) != 0, p(4) != 0, p(5) != 0);
            set(&mut |s| s.mirror = mirror)
        }
        "GetStreamMirror" => {
            put_u32(memory, w(3), u32::from(s.mirror.0));
            put_u32(memory, w(4), u32::from(s.mirror.1));
            put_u32(memory, w(5), u32::from(s.mirror.2));
            0
        }
        // (processor, stream, type, size, data)
        "SetStreamHDRMetaData" => {
            let data = bytes_at(memory, w(5), p(4).min(4096) as usize);
            let kind = p(3);
            set(&mut |s| s.hdr = (kind, data.clone()))
        }
        "GetStreamHDRMetaData" => {
            put_u32(memory, w(3), s.hdr.0);
            if w(5) != 0 {
                let n = (p(4) as usize).min(s.hdr.1.len());
                let _ = memory.write_bytes_at(w(5), &s.hdr.1[..n]);
            }
            0
        }
        _ => {
            if trace() {
                eprintln!("[d3d] VideoContext.VideoProcessor{name}: not implemented");
            }
            E_NOTIMPL
        }
    }
}

/// The texture subresource a view reads or writes: its resource id,
/// subresource index, format and size.
fn view_target(ctx: &ApiContext, view: u32, kind: Kind) -> Option<(u32, usize, u32, u32, u32)> {
    let Object::VideoView(v) = object(ctx, view)? else { return None };
    if v.kind != kind {
        return None;
    }
    let id = resource_id(ctx, v.resource)?;
    let shared = ctx.shared.borrow();
    let texture = shared.ext.get::<State>().resources.get(&id)?.texture()?;
    if v.mip >= texture.mips || v.slice >= texture.array {
        return None;
    }
    let (w, h, _) = texture.mip_size(v.mip);
    Some((id, texture.subresource(v.mip, v.slice), texture.format, w, h))
}

/// VideoProcessorBlt(processor, output view, output frame, stream
/// count, D3D11_VIDEO_PROCESSOR_STREAM[]): each enabled stream, in
/// order, into the output view's texture; the background where none
/// shows.
fn blt(ctx: &ApiContext, memory: &mut dyn GuestMemory, proc: u32, view: u32, count: u32, streams: u64) -> u64 {
    let Some(state) = processor(ctx, proc) else { return E_INVALIDARG };
    let Some((out_id, out_sub, out_format, out_w, out_h)) = view_target(ctx, view, Kind::VideoProcessorOutputView) else {
        return E_INVALIDARG;
    };
    if count == 0 || count > MAX_STREAMS || streams == 0 {
        return E_INVALIDARG;
    }
    // D3D11_VIDEO_PROCESSOR_STREAM: Enable, OutputIndex,
    // InputFrameOrField, PastFrames, FutureFrames, then six pointers
    // (the input surface the second), at 32 for a 64-bit program, 24
    // for a 32-bit one.
    let p = ptr(memory);
    let (stride, input_at) = if p == 8 { (72, 32) } else { (44, 24) };
    let mut inputs = Vec::new();
    for i in 0..u64::from(count) {
        // (The array whole: a 64-bit program's may be above 4 GiB.)
        let at = streams + i * stride;
        if memory.read_u32_at(at).unwrap_or(0) == 0 {
            continue;
        }
        // An input view: one of OTW's objects, below 4 GiB.
        let input = memory.read_ptr_at(at + input_at).unwrap_or(0) as u32;
        let Some(target) = view_target(ctx, input, Kind::VideoProcessorInputView) else {
            if trace() {
                eprintln!("[d3d] VideoProcessorBlt: stream {i}'s input {input:#x} is no input view");
            }
            return E_INVALIDARG;
        };
        inputs.push((i as usize, target));
    }
    let mut settings = state.output();
    let mut first = true;
    for (index, (in_id, in_sub, in_format, in_w, in_h)) in inputs {
        let data = {
            let shared = ctx.shared.borrow();
            let Some(texture) = shared.ext.get::<State>().resources.get(&in_id).and_then(Resource::texture) else { continue };
            texture.data.get(in_sub).cloned().unwrap_or_default()
        };
        let stream = state.stream(index);
        // Only the stream alpha fill names takes its alpha from it.
        if settings.alpha_fill == pixels::ALPHA_SOURCE_STREAM && state.alpha_fill.1 as usize != index {
            settings.alpha_fill = pixels::ALPHA_OPAQUE;
        }
        // Streams after the first go over it, with no background.
        let mut this_settings = settings;
        if !first {
            let whole = Rect::new(0, 0, out_w as i32, out_h as i32);
            let dest = stream.dest.unwrap_or(whole);
            let target = settings.target.unwrap_or(whole);
            this_settings.target = Some(Rect::new(
                dest.left.max(target.left),
                dest.top.max(target.top),
                dest.right.min(target.right),
                dest.bottom.min(target.bottom),
            ));
        }
        first = false;
        if trace() {
            let luma = (in_w * in_h) as usize;
            let sample = |at: usize| data.get(at..(at + 8).min(data.len())).unwrap_or(&[]).to_vec();
            eprintln!(
                "[d3d] VideoProcessorBlt: stream {index} format {in_format} {in_w}x{in_h} ({} bytes; luma {:?}, after it {:?}) to format {out_format} {out_w}x{out_h}, source {:?} dest {:?} target {:?} space {:?}",
                data.len(),
                sample(luma / 2 + in_w as usize / 2),
                sample(luma + luma / 4),
                stream.source,
                stream.dest,
                this_settings.target,
                stream.color_space,
            );
        }
        let input = pixels::Surface { format: in_format, width: in_w, height: in_h, data: &data };
        let mut shared = ctx.shared.borrow_mut();
        let Some(texture) = shared.ext.get_mut::<State>().resources.get_mut(&out_id).and_then(Resource::texture_mut) else { continue };
        let Some(out_data) = texture.data.get_mut(out_sub) else { continue };
        let mut output = pixels::SurfaceMut { format: out_format, width: out_w, height: out_h, data: out_data };
        pixels::blt(&input, &stream, &mut output, &this_settings);
    }
    S_OK
}

#[cfg(test)]
#[path = "video/high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::nt6::testing::{x64, Calls, Sparse};

    fn invoke(ctx: &ApiContext, m: &mut Sparse, kind: Kind, method: &str, args: &[u64]) -> u64 {
        let outcome = super::super::call(ctx, m, &format!("{}{method}", com::prefix(kind)), args).unwrap();
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn qi(ctx: &ApiContext, m: &mut Sparse, kind: Kind, this: u32, iid: &str) -> (u64, u32) {
        let _ = m.write_bytes(0x9000, &com::guid_bytes(iid));
        let hr = invoke(ctx, m, kind, "QueryInterface", &[u64::from(this), 0x9000, 0x9100]);
        (hr, get_ptr(m, 0x9100))
    }

    /// A Texture2D of `format` made through CreateTexture2D, with
    /// `data` as its initial data (rows of `pitch` bytes).
    fn texture(ctx: &ApiContext, m: &mut Sparse, device: u32, format: u32, width: u32, height: u32, data: &[u8], pitch: u32) -> u32 {
        let mut desc = Vec::new();
        // width, height, mips, array, format, samples (2), usage, bind
        // (shader resource | render target), cpu access, misc.
        for v in [width, height, 1, 1, format, 1, 0, 0, 0x28, 0, 0] {
            desc.extend(v.to_le_bytes());
        }
        let _ = m.write_bytes(0x8000, &desc);
        let _ = m.write_bytes(0x8800, data);
        // D3D11_SUBRESOURCE_DATA: pointer, pitch, slice pitch.
        let _ = m.write_ptr(0x8100, 0x8800);
        let _ = m.write_u32(0x8108, pitch);
        let _ = m.write_u32(0x810C, 0);
        assert_eq!(invoke(ctx, m, Kind::Device, "CreateTexture2D", &[u64::from(device), 0x8000, 0x8100, 0x8200]), S_OK);
        get_ptr(m, 0x8200)
    }

    fn texels(ctx: &ApiContext, va: u32) -> Vec<u8> {
        let id = resource_id(ctx, va).unwrap();
        ctx.shared.borrow().ext.get::<State>().resources.get(&id).unwrap().texture().unwrap().data[0].clone()
    }

    /// The video device and context of a new device.
    fn video(ctx: &ApiContext, m: &mut Sparse) -> (u32, u32, u32) {
        let (device, context) = super::super::create_device(ctx, m, 0);
        let (hr, vdev) = qi(ctx, m, Kind::Device, device, com::ID3D11VIDEODEVICE);
        assert_eq!(hr, S_OK);
        let (hr, vctx) = qi(ctx, m, Kind::Context, context, com::ID3D11VIDEOCONTEXT1);
        assert_eq!(hr, S_OK);
        (device, vdev, vctx)
    }

    /// CreateVideoProcessorEnumerator with a `width` x `height`
    /// progressive content description, and CreateVideoProcessor.
    fn processor_for(ctx: &ApiContext, m: &mut Sparse, vdev: u32, width: u32, height: u32) -> (u32, u32) {
        // InputFrameFormat, InputFrameRate (2), InputWidth, InputHeight,
        // OutputFrameRate (2), OutputWidth, OutputHeight, Usage.
        put_u32s(m, 0x8300, &[0, 30, 1, width, height, 30, 1, width, height, 0]);
        assert_eq!(invoke(ctx, m, Kind::VideoDevice, "CreateVideoProcessorEnumerator", &[u64::from(vdev), 0x8300, 0x8400]), S_OK);
        let enumerator = get_ptr(m, 0x8400);
        assert_eq!(invoke(ctx, m, Kind::VideoDevice, "CreateVideoProcessor", &[u64::from(vdev), u64::from(enumerator), 0, 0x8408]), S_OK);
        (enumerator, get_ptr(m, 0x8408))
    }

    #[test]
    fn the_device_and_its_context_answer_for_their_video_sides() {
        // DCLayerTree::InitializeVideoOverlaySupport: the device for
        // ID3D11VideoDevice, its context for ID3D11VideoContext (#391).
        let (ctx, mut m) = x64();
        let (device, context) = super::super::create_device(&ctx, &mut m, 0);
        let (hr, vdev) = qi(&ctx, &mut m, Kind::Device, device, com::ID3D11VIDEODEVICE);
        assert_eq!(hr, S_OK);
        assert!(matches!(object(&ctx, vdev), Some(Object::VideoDevice { device: d }) if d == device));
        // One video side per device, asked for again.
        assert_eq!(qi(&ctx, &mut m, Kind::Device, device, com::ID3D11VIDEODEVICE1), (S_OK, vdev));
        // It answers for the device's other interfaces as the device.
        assert_eq!(qi(&ctx, &mut m, Kind::VideoDevice, vdev, com::ID3D11DEVICE), (S_OK, device));
        for iid in [com::ID3D11VIDEOCONTEXT, com::ID3D11VIDEOCONTEXT1, com::ID3D11VIDEOCONTEXT2] {
            let (hr, vctx) = qi(&ctx, &mut m, Kind::Context, context, iid);
            assert_eq!(hr, S_OK, "{iid}");
            assert!(matches!(object(&ctx, vctx), Some(Object::VideoContext { context: c }) if c == context));
        }
        let (_, vctx) = qi(&ctx, &mut m, Kind::Context, context, com::ID3D11VIDEOCONTEXT);
        assert_eq!(qi(&ctx, &mut m, Kind::VideoContext, vctx, "c0bfa96c-e089-44fb-8eaf-26f8796190da"), (S_OK, context));
        // GetDevice: the ID3D11Device.
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoContext, "GetDevice", &[u64::from(vctx), 0x9200]), 0);
        assert_eq!(get_ptr(&mut m, 0x9200), device);
        // No decoder: a program decodes on the CPU.
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoDevice, "GetVideoDecoderProfileCount", &[u64::from(vdev)]), 0);
        let _ = m.write_u32(0x9300, 7);
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoDevice, "GetVideoDecoderConfigCount", &[u64::from(vdev), 0x9310, 0x9300]), E_INVALIDARG);
        assert_eq!(u32_at(&mut m, 0x9300), 0);
    }

    #[test]
    fn an_enumerator_reports_the_formats_and_caps_a_processor_has() {
        let (ctx, mut m) = x64();
        let (_, vdev, _) = video(&ctx, &mut m);
        // A content description with no size is refused.
        put_u32s(&mut m, 0x8300, &[0; 10]);
        let _ = m.write_ptr(0x8400, 0xAAAA);
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoDevice, "CreateVideoProcessorEnumerator", &[u64::from(vdev), 0x8300, 0x8400]), E_INVALIDARG);
        assert_eq!(get_ptr(&mut m, 0x8400), 0);
        let (enumerator, processor) = processor_for(&ctx, &mut m, vdev, 320, 240);
        let check = |m: &mut Sparse, format: u32| {
            assert_eq!(invoke(&ctx, m, Kind::VideoProcessorEnumerator, "CheckVideoProcessorFormat", &[u64::from(enumerator), u64::from(format), 0x9000]), S_OK);
            u32_at(m, 0x9000)
        };
        assert_eq!(check(&mut m, pixels::NV12), 3);
        assert_eq!(check(&mut m, pixels::P010), 3);
        assert_eq!(check(&mut m, pixels::YUY2), 3);
        assert_eq!(check(&mut m, format::B8G8R8A8_UNORM), 3);
        assert_eq!(check(&mut m, format::R32G32B32A32_FLOAT), 0);
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoProcessorEnumerator, "GetVideoProcessorCaps", &[u64::from(enumerator), 0x9000]), S_OK);
        let caps: [u32; 9] = u32s(&mut m, 0x9000);
        assert_eq!((caps[6], caps[7]), (1, MAX_STREAMS));
        // The content description comes back from both.
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoProcessor, "GetContentDesc", &[u64::from(processor), 0x9100]), 0);
        assert_eq!(u32s::<10>(&mut m, 0x9100)[3..5], [320, 240]);
        // Only rate conversion index 0 exists.
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoDevice, "CreateVideoProcessor", &[u64::from(vdev), u64::from(enumerator), 1, 0x8408]), E_INVALIDARG);
        // ID3D11VideoProcessorEnumerator1: NV12 BT.709 studio to BGRA sRGB.
        assert_eq!(
            invoke(&ctx, &mut m, Kind::VideoProcessorEnumerator, "CheckVideoProcessorFormatConversion", &[u64::from(enumerator), u64::from(pixels::NV12), 8, 87, 0, 0x9200]),
            S_OK
        );
        assert_eq!(u32_at(&mut m, 0x9200), 1);
    }

    #[test]
    fn a_processor_keeps_what_is_set_on_it() {
        let (ctx, mut m) = x64();
        let (_, vdev, vctx) = video(&ctx, &mut m);
        let (_, processor) = processor_for(&ctx, &mut m, vdev, 16, 16);
        let run = |m: &mut Sparse, method: &str, args: &[u64]| {
            let mut all = vec![u64::from(vctx), u64::from(processor)];
            all.extend(args);
            invoke(&ctx, m, Kind::VideoContext, method, &all)
        };
        put_u32s(&mut m, 0x9000, &[1, 2, 13, 14]);
        run(&mut m, "VideoProcessorSetStreamSourceRect", &[0, 1, 0x9000]);
        run(&mut m, "VideoProcessorGetStreamSourceRect", &[0, 0x9100, 0x9110]);
        assert_eq!((u32_at(&mut m, 0x9100), u32s::<4>(&mut m, 0x9110)), (1, [1, 2, 13, 14]));
        run(&mut m, "VideoProcessorSetStreamColorSpace1", &[0, 8]);
        run(&mut m, "VideoProcessorGetStreamColorSpace1", &[0, 0x9120]);
        assert_eq!(u32_at(&mut m, 0x9120), 8);
        run(&mut m, "VideoProcessorSetStreamRotation", &[0, 1, 2]);
        run(&mut m, "VideoProcessorGetStreamRotation", &[0, 0x9130, 0x9134]);
        assert_eq!((u32_at(&mut m, 0x9130), u32_at(&mut m, 0x9134)), (1, 2));
        // Automatic processing is on until turned off.
        run(&mut m, "VideoProcessorGetStreamAutoProcessingMode", &[0, 0x9140]);
        assert_eq!(u32_at(&mut m, 0x9140), 1);
        run(&mut m, "VideoProcessorSetStreamAutoProcessingMode", &[0, 0]);
        run(&mut m, "VideoProcessorGetStreamAutoProcessingMode", &[0, 0x9140]);
        assert_eq!(u32_at(&mut m, 0x9140), 0);
        // The stream alpha: a FLOAT fifth, on the stack on x64.
        run(&mut m, "VideoProcessorSetStreamAlpha", &[0, 1, u64::from(0.5f32.to_bits())]);
        run(&mut m, "VideoProcessorGetStreamAlpha", &[0, 0x9150, 0x9154]);
        assert_eq!((u32_at(&mut m, 0x9150), f32::from_bits(u32_at(&mut m, 0x9154))), (1, 0.5));
        // A stream past the processor's is refused.
        assert_eq!(run(&mut m, "VideoProcessorSetStreamFrameFormat", &[8, 0]), E_INVALIDARG);
        put_u32s(&mut m, 0x9200, &[0.25f32.to_bits(), 0.5f32.to_bits(), 0.75f32.to_bits(), 1.0f32.to_bits()]);
        run(&mut m, "VideoProcessorSetOutputBackgroundColor", &[0, 0x9200]);
        run(&mut m, "VideoProcessorGetOutputBackgroundColor", &[0x9300, 0x9310]);
        assert_eq!((u32_at(&mut m, 0x9300), u32s::<4>(&mut m, 0x9310)), (0, u32s::<4>(&mut m, 0x9200)));
        run(&mut m, "VideoProcessorSetOutputColorSpace1", &[0]);
        run(&mut m, "VideoProcessorGetOutputColorSpace1", &[0x9320]);
        assert_eq!(u32_at(&mut m, 0x9320), 0);
        // No decoder behind the context's decoder methods.
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoContext, "DecoderEndFrame", &[u64::from(vctx), 0]), E_INVALIDARG);
        let _ = vdev;
    }

    #[test]
    fn views_hold_their_texture_and_refuse_what_the_processor_cannot_use() {
        let (ctx, mut m) = x64();
        let (device, vdev, _) = video(&ctx, &mut m);
        let (enumerator, _) = processor_for(&ctx, &mut m, vdev, 4, 2);
        let nv12 = texture(&ctx, &mut m, device, pixels::NV12, 4, 2, &[0; 12], 4);
        // FourCC, TEXTURE2D, mip 0, slice 0.
        put_u32s(&mut m, 0x8500, &[0, 1, 0, 0]);
        let make = |m: &mut Sparse, method: &str, texture: u32| {
            let _ = m.write_ptr(0x8600, 0xAAAA);
            let hr = invoke(&ctx, m, Kind::VideoDevice, method, &[u64::from(vdev), u64::from(texture), u64::from(enumerator), 0x8500, 0x8600]);
            (hr, get_ptr(m, 0x8600))
        };
        let (hr, view) = make(&mut m, "CreateVideoProcessorInputView", nv12);
        assert_eq!(hr, S_OK);
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoProcessorInputView, "GetResource", &[u64::from(view), 0x8700]), 0);
        assert_eq!(get_ptr(&mut m, 0x8700), nv12);
        // The program's references go; the view's keeps the texture.
        invoke(&ctx, &mut m, Kind::Texture2D, "Release", &[u64::from(nv12)]);
        invoke(&ctx, &mut m, Kind::Texture2D, "Release", &[u64::from(nv12)]);
        assert!(object(&ctx, nv12).is_some());
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoProcessorInputView, "Release", &[u64::from(view)]), 0);
        assert!(object(&ctx, nv12).is_none());
        // A format the processor does not take, and a mip past the
        // texture's.
        let float = texture(&ctx, &mut m, device, format::R32G32B32A32_FLOAT, 2, 2, &[0; 64], 32);
        assert_eq!(make(&mut m, "CreateVideoProcessorOutputView", float), (E_INVALIDARG, 0));
        let bgra = texture(&ctx, &mut m, device, format::B8G8R8A8_UNORM, 2, 2, &[0; 16], 8);
        // An output view's TEXTURE2D.
        put_u32s(&mut m, 0x8500, &[1, 0, 0, 0]);
        assert_eq!(make(&mut m, "CreateVideoProcessorOutputView", bgra).0, S_OK);
        put_u32s(&mut m, 0x8500, &[3, 0, 0, 0]);
        assert_eq!(make(&mut m, "CreateVideoProcessorOutputView", bgra), (E_INVALIDARG, 0));
    }

    /// DCSurfaceVideo::CallVideoProcessorBlt: an NV12 frame into a BGRA
    /// swap chain buffer, through views, with the stream's source and
    /// destination rectangles and the output's target rectangle; BT.601
    /// studio range in, full-range RGB out.
    #[test]
    fn video_processor_blt_converts_an_nv12_texture_into_a_bgra_one() {
        let (ctx, mut m) = x64();
        let (device, vdev, vctx) = video(&ctx, &mut m);
        let (enumerator, processor) = processor_for(&ctx, &mut m, vdev, 4, 2);
        // 4x2 NV12: white, black | red, red; one chroma pair per 2x2.
        let frame = [235, 16, 81, 81, 235, 16, 81, 81, 128, 128, 90, 240];
        let nv12 = texture(&ctx, &mut m, device, pixels::NV12, 4, 2, &frame, 4);
        assert_eq!(texels(&ctx, nv12), frame);
        let bgra = texture(&ctx, &mut m, device, format::B8G8R8A8_UNORM, 8, 2, &[0x11; 64], 32);
        let view = |m: &mut Sparse, method: &str, texture: u32, desc: [u32; 4]| {
            put_u32s(m, 0x8500, &desc);
            assert_eq!(invoke(&ctx, m, Kind::VideoDevice, method, &[u64::from(vdev), u64::from(texture), u64::from(enumerator), 0x8500, 0x8600]), S_OK);
            get_ptr(m, 0x8600)
        };
        let input = view(&mut m, "CreateVideoProcessorInputView", nv12, [0, 1, 0, 0]);
        let output = view(&mut m, "CreateVideoProcessorOutputView", bgra, [1, 0, 0, 0]);
        let run = |m: &mut Sparse, method: &str, args: &[u64]| {
            let mut all = vec![u64::from(vctx), u64::from(processor)];
            all.extend(args);
            invoke(&ctx, m, Kind::VideoContext, method, &all)
        };
        // The source's right half (red) into x 2..6, the target x 1..7.
        put_u32s(&mut m, 0x9000, &[2, 0, 4, 2]);
        run(&mut m, "VideoProcessorSetStreamSourceRect", &[0, 1, 0x9000]);
        put_u32s(&mut m, 0x9010, &[2, 0, 6, 2]);
        run(&mut m, "VideoProcessorSetStreamDestRect", &[0, 1, 0x9010]);
        put_u32s(&mut m, 0x9020, &[1, 0, 7, 2]);
        run(&mut m, "VideoProcessorSetOutputTargetRect", &[1, 0x9020]);
        // DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601 in, RGB full out.
        run(&mut m, "VideoProcessorSetStreamColorSpace1", &[0, 6]);
        run(&mut m, "VideoProcessorSetOutputColorSpace1", &[0]);
        // D3D11_VIDEO_PROCESSOR_STREAM (x64: 72 bytes, the input surface
        // at 32).
        let mut stream = vec![0u8; 72];
        stream[0..4].copy_from_slice(&1u32.to_le_bytes());
        stream[32..40].copy_from_slice(&u64::from(input).to_le_bytes());
        let _ = m.write_bytes(0x9100, &stream);
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoContext, "VideoProcessorBlt", &[u64::from(vctx), u64::from(processor), u64::from(output), 0, 1, 0x9100]), S_OK);
        let out = texels(&ctx, bgra);
        let px = |x: usize, y: usize| out[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4].to_vec();
        // Outside the target: as it was; in it, outside the destination:
        // the (black) background; the destination: red, stretched.
        assert_eq!(px(0, 0), [0x11; 4]);
        assert_eq!(px(7, 1), [0x11; 4]);
        assert_eq!(px(1, 0), [0, 0, 0, 255]);
        assert_eq!(px(6, 1), [0, 0, 0, 255]);
        for x in 2..6 {
            assert_eq!(px(x, 0), [0, 0, 254, 255], "x {x}");
            assert_eq!(px(x, 1), [0, 0, 254, 255], "x {x}");
        }
        // A stream with no input view, and none enabled at all.
        let _ = m.write_bytes(0x9100 + 32, &[0; 8]);
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoContext, "VideoProcessorBlt", &[u64::from(vctx), u64::from(processor), u64::from(output), 0, 1, 0x9100]), E_INVALIDARG);
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoContext, "VideoProcessorBlt", &[u64::from(vctx), u64::from(processor), u64::from(output), 0, 0, 0x9100]), E_INVALIDARG);
    }

    #[test]
    fn an_nv12_texture_maps_with_its_chroma_rows_after_its_luma_rows() {
        // TextureHostWrapperD3D11 fills its NV12 textures on the CPU:
        // Map hands out the luma rows, then the chroma rows, at one
        // pitch (#391).
        let (ctx, mut m) = x64();
        let (device, context) = super::super::create_device(&ctx, &mut m, 0);
        let nv12 = texture(&ctx, &mut m, device, pixels::NV12, 4, 2, &[1; 12], 4);
        // Odd sides are refused, as on Windows.
        let mut desc = Vec::new();
        for v in [3u32, 2, 1, 1, pixels::NV12, 1, 0, 0, 0x8, 0, 0] {
            desc.extend(v.to_le_bytes());
        }
        let _ = m.write_bytes(0x8000, &desc);
        assert_eq!(invoke(&ctx, &mut m, Kind::Device, "CreateTexture2D", &[u64::from(device), 0x8000, 0, 0x8200]), E_INVALIDARG);
        // (Map needs memory that can map a region.)
        let mut c = Calls::new(Sparse(m.0.clone(), m.1));
        let mut on = |name: &str, args: &[u64]| {
            let outcome = super::super::call(&ctx, &mut c, &format!("{}{name}", com::prefix(Kind::Context)), args).unwrap();
            outcome.wide.unwrap_or(u64::from(outcome.value))
        };
        assert_eq!(on("Map", &[u64::from(context), u64::from(nv12), 0, 3, 0, 0x9000]), S_OK);
        drop(on);
        let data = get_ptr(&mut c.memory, 0x9000);
        assert_eq!((u32_at(&mut c.memory, 0x9008), u32_at(&mut c.memory, 0x900C)), (4, 12));
        assert_eq!(c.memory.read_bytes(data, 12).unwrap(), [1; 12]);
        let _ = c.memory.write_bytes(data + 8, &[128, 129, 130, 131]);
        super::super::call(&ctx, &mut c, &format!("{}Unmap", com::prefix(Kind::Context)), &[u64::from(context), u64::from(nv12), 0]).unwrap();
        assert_eq!(texels(&ctx, nv12)[8..], [128, 129, 130, 131]);
        // The video formats' support bits.
        assert_eq!(invoke(&ctx, &mut m, Kind::Device, "CheckFormatSupport", &[u64::from(device), u64::from(pixels::NV12), 0x9100]), S_OK);
        let bits = u32_at(&mut m, 0x9100);
        assert_eq!(bits & 0x3000_0020, 0x3000_0020);
    }
}
