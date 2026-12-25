//! DirectComposition takes a 64-bit program's pointers whole (#2028): its
//! exports and methods cut their whole arguments (`p(N)`), so the IID and
//! out of DCompositionCreateDevice, the surface handle's out, every
//! object's out of the device, a transform group's array, a visual's
//! matrix and clip, a matrix transform's matrix, a surface's update and
//! scroll rectangles and BeginDraw's outs above 4 GiB were read and
//! written at their low halves (one at 0x8_0000_0000 at 0: E_POINTER).
//! Each is called as the program calls it, every pointer at 0x8_0000_0000
//! and up; an object's out and an array element are 8 bytes; nothing is
//! written in the low 64 KiB.
//!
//! The SDK's layouts relied on: D2D_MATRIX_3X2_F six FLOATs, D2D_RECT_F
//! four, RECT four LONGs, POINT (BeginDraw's offset) two;
//! DCOMPOSITION_FRAME_STATISTICS 40 bytes; DXGI_SWAP_CHAIN_DESC1 {
//! Width 0, Height 4, Format 8, .., BufferCount 28, .., Flags 44 }.

use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn invoke(ctx: &ApiContext, m: &mut High, kind: Kind, this: u32, method: &str, args: &[u64]) -> u64 {
    let mut all = vec![u64::from(this)];
    all.extend(args);
    let outcome = super::super::call(ctx, m, &format!("{}{method}", com::prefix(kind)), &all).unwrap();
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn export(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = super::super::call(ctx, m, name, args).unwrap();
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

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A composition device made through the export, its IID and out at the
/// heap's start.
fn device(ctx: &ApiContext, m: &mut High) -> u32 {
    m.write_bytes_at(HEAP, &com::guid_bytes(com::IDCOMPOSITIONDESKTOPDEVICE)).unwrap();
    m.write_bytes_at(HEAP + 0x10, &[0xEE; 8]).unwrap();
    assert_eq!(export(ctx, m, "DCompositionCreateDevice3", &[0, HEAP, HEAP + 0x10]), S_OK);
    let device = object_at(m, HEAP + 0x10);
    assert!(matches!(object(ctx, device), Some(Object::DcompDevice { .. })));
    device
}

#[test]
fn the_device_hands_out_its_objects_through_outs_above_4_gib() {
    let (ctx, mut m) = x64();
    let dcomp = device(&ctx, &mut m);
    let call = |m: &mut High, method: &str, args: &[u64]| invoke(&ctx, m, Kind::DcompDevice, dcomp, method, args);
    m.write_bytes_at(HEAP + 0x100, &[0xEE; 0x100]).unwrap();
    for (i, method) in ["CreateVisual", "CreateRectangleClip", "CreateEffectGroup", "CreateAnimation", "CreateTranslateTransform", "CreateMatrixTransform"].into_iter().enumerate() {
        assert_eq!(call(&mut m, method, &[HEAP + 0x100 + 8 * i as u64]), S_OK, "{method}");
        object_at(&mut m, HEAP + 0x100 + 8 * i as u64);
    }
    // A group of the translate and the matrix, from an array up there.
    let (translate, matrix) = (m.read_u64_at(HEAP + 0x120).unwrap(), m.read_u64_at(HEAP + 0x128).unwrap());
    m.write_u64_at(HEAP + 0x200, translate).unwrap();
    m.write_u64_at(HEAP + 0x208, matrix).unwrap();
    assert_eq!(call(&mut m, "CreateTransformGroup", &[HEAP + 0x200, 2, HEAP + 0x210]), S_OK);
    let group = object_at(&mut m, HEAP + 0x210);
    assert!(matches!(object(&ctx, group), Some(Object::DcompTransform(Transform::Group(members))) if members == [translate as u32, matrix as u32]));
    // A surface, a surface factory, a surface for a handle made by the
    // export, a target.
    assert_eq!(call(&mut m, "CreateSurface", &[16, 8, u64::from(format::B8G8R8A8_UNORM), 0, HEAP + 0x300]), S_OK);
    object_at(&mut m, HEAP + 0x300);
    let (d3d, _) = super::super::create_device(&ctx, &mut m, 0);
    assert_eq!(call(&mut m, "CreateSurfaceFactory", &[d3d.into(), HEAP + 0x308]), S_OK);
    object_at(&mut m, HEAP + 0x308);
    assert_eq!(export(&ctx, &mut m, "DCompositionCreateSurfaceHandle", &[0, 0, HEAP + 0x310]), S_OK);
    let handle = m.read_u64_at(HEAP + 0x310).unwrap();
    assert!(handle != 0 && handle < 1 << 32, "a handle, 8 bytes: {handle:#x}");
    assert_eq!(call(&mut m, "CreateSurfaceFromHandle", &[handle, HEAP + 0x318]), S_OK);
    object_at(&mut m, HEAP + 0x318);
    assert_eq!(call(&mut m, "CreateTargetForHwnd", &[0x1234, 1, HEAP + 0x320]), S_OK);
    object_at(&mut m, HEAP + 0x320);
    assert_eq!(call(&mut m, "GetFrameStatistics", &[HEAP + 0x400]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x400, 40).unwrap(), [0; 40]);
    low_half_untouched(&m);
}

#[test]
fn a_visuals_matrix_and_clip_and_a_matrix_transforms_matrix_are_read_whole() {
    let (ctx, mut m) = x64();
    let dcomp = device(&ctx, &mut m);
    assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, dcomp, "CreateVisual", &[HEAP + 0x100]), S_OK);
    let visual = object_at(&mut m, HEAP + 0x100);
    let matrix = [2.0, 0.0, 0.0, 3.0, 10.0, 20.0];
    m.write_bytes_at(HEAP + 0x1000, &floats(&matrix)).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, visual, "SetTransform", &[HEAP + 0x1000]), S_OK);
    assert_eq!(with_visual(&ctx, visual, |v| v.transform.to_vec()), Some(matrix.to_vec()));
    m.write_bytes_at(HEAP + 0x1100, &floats(&[1.0, 2.0, 30.0, 40.0])).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::DcompVisual, visual, "SetClip", &[HEAP + 0x1100]), S_OK);
    assert!(matches!(with_visual(&ctx, visual, |v| v.clip), Some(Clip::Rect(r)) if r == [1.0, 2.0, 30.0, 40.0]));
    // A matrix transform's SetMatrix, the matrix at the heap's start.
    assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, dcomp, "CreateMatrixTransform", &[HEAP + 0x108]), S_OK);
    let transform = object_at(&mut m, HEAP + 0x108);
    m.write_bytes_at(HEAP, &floats(&matrix)).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::DcompMatrix, transform, "SetMatrix", &[HEAP]), S_OK);
    let Some(Object::DcompTransform(mut t)) = object(&ctx, transform) else { panic!("a transform") };
    assert_eq!(t.properties().to_vec(), matrix.to_vec());
    low_half_untouched(&m);
}

#[test]
fn a_surface_draws_through_rectangles_and_outs_above_4_gib() {
    let (ctx, mut m) = x64();
    let dcomp = device(&ctx, &mut m);
    assert_eq!(invoke(&ctx, &mut m, Kind::DcompDevice, dcomp, "CreateSurface", &[16, 8, u64::from(format::B8G8R8A8_UNORM), 0, HEAP + 0x100]), S_OK);
    let surface = object_at(&mut m, HEAP + 0x100);
    let call = |m: &mut High, method: &str, args: &[u64]| invoke(&ctx, m, Kind::DcompSurface, surface, method, args);
    // (update rect, iid, &texture, &offset), all up there.
    m.write_bytes_at(HEAP + 0x200, &words(&[2, 1, 10, 5])).unwrap();
    m.write_bytes_at(HEAP + 0x300, &com::guid_bytes(com::IUNKNOWN)).unwrap();
    m.write_bytes_at(HEAP + 0x400, &[0xEE; 16]).unwrap();
    assert_eq!(call(&mut m, "BeginDraw", &[HEAP + 0x200, HEAP + 0x300, HEAP + 0x400, HEAP + 0x408]), S_OK);
    let texture = object_at(&mut m, HEAP + 0x400);
    assert_eq!(m.read_u64_at(HEAP + 0x408), Some(0));
    assert_eq!(with_surface(&ctx, surface, |s| s.drawing), Some(Some((texture, [2, 1, 10, 5]))));
    assert_eq!(call(&mut m, "EndDraw", &[]), S_OK);
    // Scrolled and trimmed by rectangles up there.
    m.write_bytes_at(HEAP + 0x500, &words(&[0, 0, 16, 8, 0, 0, 8, 8])).unwrap();
    assert_eq!(call(&mut m, "Scroll", &[HEAP + 0x500, HEAP + 0x510, 1, 0]), S_OK);
    // An empty rectangle up there is refused, as one below 4 GiB is.
    m.write_bytes_at(HEAP + 0x600, &words(&[4, 4, 4, 4])).unwrap();
    assert_eq!(call(&mut m, "Scroll", &[HEAP + 0x600, 0, 1, 0]), E_INVALIDARG);
    low_half_untouched(&m);
}

#[test]
fn a_swap_chain_for_a_surface_handle_takes_its_description_and_out_whole() {
    let (ctx, mut m) = x64();
    let (device, _) = super::super::create_device(&ctx, &mut m, 0);
    assert_eq!(export(&ctx, &mut m, "DCompositionCreateSurfaceHandle", &[0, 0, HEAP]), S_OK);
    let handle = m.read_u64_at(HEAP).unwrap();
    let media = new_object(&ctx, &mut m, Object::FactoryMedia);
    let mut desc = vec![0u8; 48];
    desc[..12].copy_from_slice(&words(&[32, 16, format::B8G8R8A8_UNORM]));
    desc[28..32].copy_from_slice(&2u32.to_le_bytes());
    m.write_bytes_at(HEAP + 0x100, &desc).unwrap();
    m.write_bytes_at(HEAP + 0x200, &[0xEE; 16]).unwrap();
    let hr = invoke(&ctx, &mut m, Kind::FactoryMedia, media, "CreateSwapChainForCompositionSurfaceHandle", &[device.into(), handle, HEAP + 0x100, 0, HEAP + 0x200]);
    assert_eq!(hr, S_OK);
    let chain = object_at(&mut m, HEAP + 0x200);
    assert!(matches!(object(&ctx, chain), Some(Object::SwapChain(c)) if (c.width, c.height) == (32, 16) && c.surface != 0));
    assert_eq!(invoke(&ctx, &mut m, Kind::FactoryMedia, media, "CreateDecodeSwapChainForCompositionSurfaceHandle", &[0, 0, 0, 0, 0, HEAP + 0x208]), DXGI_ERROR_UNSUPPORTED);
    assert_eq!(m.read_u64_at(HEAP + 0x208), Some(0));
    low_half_untouched(&m);
}
