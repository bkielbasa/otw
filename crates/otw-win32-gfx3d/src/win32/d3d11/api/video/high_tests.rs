//! Direct3D 11's video interfaces take a 64-bit program's pointers whole
//! (#2028): their methods have the call's whole arguments and cut them
//! (`p(N)`), so a content description, a rectangle, a colour space, a
//! palette, HDR metadata, the outs of the Get methods and VideoProcessorBlt's
//! stream array above 4 GiB were read and written at their low halves (one
//! at 0x8_0000_0000 at 0, taken for NULL). Each method is called as the
//! program calls it, every pointer at 0x8_0000_0000 and up; an object's
//! out is 8 bytes; what a method gives up there is what it gives below
//! 4 GiB; nothing is written in the low 64 KiB.
//!
//! The SDK's x64 layouts relied on: D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
//! D3D11_VIDEO_PROCESSOR_CAPS, RECT, DXGI_RATIONAL: UINTs and LONGs only;
//! D3D11_VIDEO_PROCESSOR_STREAM: Enable 0, OutputIndex 4,
//! InputFrameOrField 8, PastFrames 12, FutureFrames 16, ppPastSurfaces
//! 24, pInputSurface 32, ... 72 bytes.

use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;
/// Below 4 GiB, to compare with (and for what is not this file's: the
/// textures' descriptions).
const LOW: u64 = 0x5000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn invoke(ctx: &ApiContext, m: &mut High, kind: Kind, method: &str, args: &[u64]) -> u64 {
    let outcome = super::super::call(ctx, m, &format!("{}{method}", com::prefix(kind)), args).unwrap();
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// An object written 8 bytes at `at`.
fn object_at(m: &mut High, at: u64) -> u32 {
    let va = m.read_u64_at(at).unwrap();
    assert!(va != 0 && va < 1 << 32, "an object, written whole at {at:#x}: {va:#x}");
    va as u32
}

fn qi(ctx: &ApiContext, m: &mut High, kind: Kind, this: u32, iid: &str, at: u64) -> u32 {
    m.write_bytes_at(at, &com::guid_bytes(iid)).unwrap();
    m.write_u64_at(at + 0x10, u64::MAX).unwrap();
    assert_eq!(invoke(ctx, m, kind, "QueryInterface", &[u64::from(this), at, at + 0x10]), S_OK);
    object_at(m, at + 0x10)
}

/// The video device and context, a processor of a 4x2 description at
/// the heap's start (its low half 0) and its enumerator.
fn processor(ctx: &ApiContext, m: &mut High) -> (u32, u32, u32, u32, u32) {
    let (device, context) = super::super::create_device(ctx, m, 0);
    let vdev = qi(ctx, m, Kind::Device, device, com::ID3D11VIDEODEVICE, HEAP + 0x100);
    let vctx = qi(ctx, m, Kind::Context, context, com::ID3D11VIDEOCONTEXT1, HEAP + 0x140);
    put_u32s(m, HEAP, &[0, 30, 1, 4, 2, 30, 1, 4, 2, 0]);
    m.write_u64_at(HEAP + 0x200, u64::MAX).unwrap();
    assert_eq!(invoke(ctx, m, Kind::VideoDevice, "CreateVideoProcessorEnumerator", &[u64::from(vdev), HEAP, HEAP + 0x200]), S_OK);
    let enumerator = object_at(m, HEAP + 0x200);
    m.write_u64_at(HEAP + 0x208, u64::MAX).unwrap();
    assert_eq!(invoke(ctx, m, Kind::VideoDevice, "CreateVideoProcessor", &[u64::from(vdev), u64::from(enumerator), 0, HEAP + 0x208]), S_OK);
    (device, vdev, vctx, enumerator, object_at(m, HEAP + 0x208))
}

#[test]
fn the_video_devices_and_enumerators_descriptions_and_outs_are_whole() {
    let (ctx, mut m) = x64();
    let (device, vdev, vctx, enumerator, _) = processor(&ctx, &mut m);
    // The description read whole: the enumerator's is the one given.
    assert_eq!(invoke(&ctx, &mut m, Kind::VideoProcessorEnumerator, "GetVideoProcessorContentDesc", &[u64::from(enumerator), HEAP + 0x300]), S_OK);
    assert_eq!(u32s::<10>(&mut m, HEAP + 0x300), u32s::<10>(&mut m, HEAP));
    // The caps and a format's support where they are, as below 4 GiB.
    for at in [HEAP + 0x400, LOW] {
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoProcessorEnumerator, "GetVideoProcessorCaps", &[u64::from(enumerator), at]), S_OK);
        assert_eq!(invoke(&ctx, &mut m, Kind::VideoProcessorEnumerator, "CheckVideoProcessorFormat", &[u64::from(enumerator), u64::from(pixels::NV12), at + 0x40]), S_OK);
    }
    assert_eq!(u32s::<9>(&mut m, HEAP + 0x400), u32s::<9>(&mut m, LOW));
    assert_eq!(u32s::<1>(&mut m, HEAP + 0x440), [FORMAT_INPUT | FORMAT_OUTPUT]);
    // GetDevice: the device, 8 bytes.
    m.write_u64_at(HEAP + 0x500, u64::MAX).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::VideoContext, "GetDevice", &[u64::from(vctx), HEAP + 0x500]), 0);
    assert_eq!(object_at(&mut m, HEAP + 0x500), device);
    // No decoder: its count 0 at the whole out.
    put_u32s(&mut m, HEAP + 0x600, &[7]);
    assert_eq!(invoke(&ctx, &mut m, Kind::VideoDevice, "GetVideoDecoderConfigCount", &[u64::from(vdev), HEAP + 0x610, HEAP + 0x600]), E_INVALIDARG);
    assert_eq!(u32s::<1>(&mut m, HEAP + 0x600), [0]);
    // A refused processor's out: 0, all 8 bytes.
    m.write_u64_at(HEAP + 0x700, u64::MAX).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::VideoDevice, "CreateVideoProcessor", &[u64::from(vdev), u64::from(enumerator), 1, HEAP + 0x700]), E_INVALIDARG);
    assert_eq!(m.read_u64_at(HEAP + 0x700), Some(0));
    low_half_untouched(&m);
}

#[test]
fn a_processors_settings_are_read_and_given_back_whole() {
    let (ctx, mut m) = x64();
    let (_, _, vctx, _, processor) = processor(&ctx, &mut m);
    let run = |m: &mut High, method: &str, args: &[u64]| {
        let mut all = vec![u64::from(vctx), u64::from(processor)];
        all.extend(args);
        invoke(&ctx, m, Kind::VideoContext, &format!("VideoProcessor{method}"), &all)
    };
    // The target rectangle.
    put_u32s(&mut m, HEAP + 0x1000, &[1, 0, 3, 2]);
    run(&mut m, "SetOutputTargetRect", &[1, HEAP + 0x1000]);
    run(&mut m, "GetOutputTargetRect", &[HEAP + 0x1010, HEAP + 0x1020]);
    assert_eq!(u32s::<1>(&mut m, HEAP + 0x1010), [1]);
    assert_eq!(u32s::<4>(&mut m, HEAP + 0x1020), [1, 0, 3, 2]);
    // The output colour space (a bit field read whole) and the stream's.
    put_u32s(&mut m, HEAP + 0x1100, &[0b1011]);
    run(&mut m, "SetOutputColorSpace", &[HEAP + 0x1100]);
    run(&mut m, "GetOutputColorSpace", &[HEAP + 0x1110]);
    assert_eq!(u32s::<1>(&mut m, HEAP + 0x1110), [0b1011]);
    put_u32s(&mut m, HEAP + 0x1200, &[0b0110]);
    run(&mut m, "SetStreamColorSpace", &[0, HEAP + 0x1200]);
    run(&mut m, "GetStreamColorSpace", &[0, HEAP + 0x1210]);
    assert_eq!(u32s::<1>(&mut m, HEAP + 0x1210), [0b0110]);
    // A palette and the output's HDR metadata, read and written whole.
    put_u32s(&mut m, HEAP + 0x1300, &[0xFF00_0000, 0xFF11_2233, 0xFF44_5566, 0xFF77_8899]);
    run(&mut m, "SetStreamPalette", &[0, 4, HEAP + 0x1300]);
    run(&mut m, "GetStreamPalette", &[0, 4, HEAP + 0x1400]);
    assert_eq!(u32s::<4>(&mut m, HEAP + 0x1400), u32s::<4>(&mut m, HEAP + 0x1300));
    m.write_bytes_at(HEAP + 0x1500, b"hdr10 metadata").unwrap();
    run(&mut m, "SetOutputHDRMetaData", &[1, 14, HEAP + 0x1500]);
    run(&mut m, "GetOutputHDRMetaData", &[HEAP + 0x1600, 14, HEAP + 0x1610]);
    assert_eq!(u32s::<1>(&mut m, HEAP + 0x1600), [1]);
    assert_eq!(m.read_bytes_at(HEAP + 0x1610, 14).unwrap(), b"hdr10 metadata");
    // The stereo format's six outs, each whole.
    run(&mut m, "SetStreamStereoFormat", &[0, 1, 3, 1, 0, 2, 5]);
    let outs: Vec<u64> = (0..6).map(|i| HEAP + 0x1700 + 0x10 * i).collect();
    let mut args = vec![0];
    args.extend(&outs);
    run(&mut m, "GetStreamStereoFormat", &args);
    let got: Vec<u32> = outs.iter().map(|&at| u32s::<1>(&mut m, at)[0]).collect();
    assert_eq!(got, [1, 3, 1, 0, 2, 5]);
    low_half_untouched(&m);
}

/// A Texture2D of `format` (its description and data below 4 GiB: the
/// device's methods are not this file's).
fn texture(ctx: &ApiContext, m: &mut High, device: u32, format: u32, width: u32, height: u32, data: &[u8], pitch: u32) -> u32 {
    let desc: Vec<u8> = [width, height, 1, 1, format, 1, 0, 0, 0x28, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
    m.write_bytes_at(LOW, &desc).unwrap();
    m.write_bytes_at(LOW + 0x800, data).unwrap();
    m.write_u64_at(LOW + 0x100, LOW + 0x800).unwrap();
    put_u32s(m, LOW + 0x108, &[pitch, 0]);
    assert_eq!(invoke(ctx, m, Kind::Device, "CreateTexture2D", &[u64::from(device), LOW, LOW + 0x100, LOW + 0x200]), S_OK);
    m.read_u64_at(LOW + 0x200).unwrap() as u32
}

#[test]
fn video_processor_blts_stream_array_and_the_views_outs_are_whole() {
    let (ctx, mut m) = x64();
    let (device, vdev, vctx, enumerator, processor) = processor(&ctx, &mut m);
    let nv12 = texture(&ctx, &mut m, device, pixels::NV12, 4, 2, &[235, 16, 81, 81, 235, 16, 81, 81, 128, 128, 90, 240], 4);
    let bgra = texture(&ctx, &mut m, device, format::B8G8R8A8_UNORM, 4, 2, &[0x11; 32], 16);
    // The views' descriptions and outs above 4 GiB.
    let view = |m: &mut High, method: &str, texture: u32, desc: [u32; 4], at: u64| {
        put_u32s(m, at, &desc);
        m.write_u64_at(at + 0x10, u64::MAX).unwrap();
        assert_eq!(invoke(&ctx, m, Kind::VideoDevice, method, &[u64::from(vdev), u64::from(texture), u64::from(enumerator), at, at + 0x10]), S_OK);
        object_at(m, at + 0x10)
    };
    let input = view(&mut m, "CreateVideoProcessorInputView", nv12, [0, 1, 0, 0], HEAP + 0x2000);
    let output = view(&mut m, "CreateVideoProcessorOutputView", bgra, [1, 0, 0, 0], HEAP + 0x2100);
    // The view's own description, written whole.
    assert_eq!(invoke(&ctx, &mut m, Kind::VideoProcessorInputView, "GetDesc", &[u64::from(input), HEAP + 0x2200]), 0);
    assert_eq!(u32s::<4>(&mut m, HEAP + 0x2200), [0, 1, 0, 0]);
    // One enabled stream at the very start of a page above 4 GiB.
    let mut stream = vec![0u8; 72];
    stream[0..4].copy_from_slice(&1u32.to_le_bytes());
    stream[32..40].copy_from_slice(&u64::from(input).to_le_bytes());
    m.write_bytes_at(HEAP + 0x3000, &stream).unwrap();
    let blt = [u64::from(vctx), u64::from(processor), u64::from(output), 0, 1, HEAP + 0x3000];
    assert_eq!(invoke(&ctx, &mut m, Kind::VideoContext, "VideoProcessorBlt", &blt), S_OK);
    let id = resource_id(&ctx, bgra).unwrap();
    let out = ctx.shared.borrow().ext.get::<State>().resources.get(&id).unwrap().texture().unwrap().data[0].clone();
    assert_ne!(out, vec![0x11; 32], "the frame drawn");
    low_half_untouched(&m);
}
