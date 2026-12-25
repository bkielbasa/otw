//! ID3D11Device's methods take a 64-bit program's pointers whole (#2028):
//! they cut their whole arguments (`p(N)`), so a description, the initial
//! data (D3D11_SUBRESOURCE_DATA and the bytes it points to), an input
//! layout's semantic names, a state's description and every out above
//! 4 GiB were read and written at their low halves (one at 0x8_0000_0000
//! at 0: no object made, S_FALSE). Each method is called as the program
//! calls it, every pointer at 0x8_0000_0000 and up; an object's out is 8
//! bytes; nothing is written in the low 64 KiB.
//!
//! The SDK's x64 layouts relied on: D3D11_SUBRESOURCE_DATA { pSysMem 0,
//! SysMemPitch 8, SysMemSlicePitch 12 }, 16 bytes;
//! D3D11_INPUT_ELEMENT_DESC { SemanticName 0, SemanticIndex 8, Format 12,
//! InputSlot 16, AlignedByteOffset 20, InputSlotClass 24,
//! InstanceDataStepRate 28 }, 32 bytes; D3D11_BUFFER_DESC,
//! D3D11_TEXTURE2D_DESC, D3D11_BLEND_DESC, D3D11_QUERY_DESC: UINTs only.

use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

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

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn data_of(ctx: &ApiContext, va: u32) -> Vec<u8> {
    let id = resource_id(ctx, va).unwrap();
    let shared = ctx.shared.borrow();
    match &shared.ext.get::<State>().resources.get(&id).unwrap().data {
        Data::Buffer(data) => data.clone(),
        Data::Texture(texture) => texture.data[0].clone(),
    }
}

#[test]
fn a_buffers_and_a_textures_descriptions_and_initial_data_are_read_whole() {
    let (ctx, mut m) = x64();
    let (device, context) = super::super::create_device(&ctx, &mut m, 0);
    let call = |m: &mut High, method: &str, args: &[u64]| {
        let mut all = vec![u64::from(device)];
        all.extend(args);
        invoke(&ctx, m, Kind::Device, method, &all)
    };
    // A 16-byte vertex buffer: its description at the heap's start (low
    // half 0), the initial data's entry and bytes after it.
    m.write_bytes_at(HEAP, &words(&[16, 0, 1, 0, 0, 0])).unwrap();
    let bytes: Vec<u8> = (1..=16).collect();
    m.write_bytes_at(HEAP + 0x1000, &bytes).unwrap();
    m.write_u64_at(HEAP + 0x100, HEAP + 0x1000).unwrap();
    m.write_u64_at(HEAP + 0x200, u64::MAX).unwrap();
    assert_eq!(call(&mut m, "CreateBuffer", &[HEAP, HEAP + 0x100, HEAP + 0x200]), S_OK);
    assert_eq!(data_of(&ctx, object_at(&mut m, HEAP + 0x200)), bytes);
    // A 2x2 BGRA texture, its rows 16 bytes apart up there.
    m.write_bytes_at(HEAP + 0x300, &words(&[2, 2, 1, 1, format::B8G8R8A8_UNORM, 1, 0, 0, 0x8, 0, 0])).unwrap();
    m.write_bytes_at(HEAP + 0x2000, &[0xAA; 8]).unwrap();
    m.write_bytes_at(HEAP + 0x2010, &[0xBB; 8]).unwrap();
    m.write_u64_at(HEAP + 0x400, HEAP + 0x2000).unwrap();
    m.write_bytes_at(HEAP + 0x408, &words(&[16, 0])).unwrap();
    assert_eq!(call(&mut m, "CreateTexture2D", &[HEAP + 0x300, HEAP + 0x400, HEAP + 0x500]), S_OK);
    let texture = object_at(&mut m, HEAP + 0x500);
    assert_eq!(data_of(&ctx, texture), [[0xAA; 8], [0xBB; 8]].concat());
    // A view of it with its description up there, and one of the whole.
    m.write_bytes_at(HEAP + 0x600, &words(&[format::B8G8R8A8_UNORM, 4, 0, 1, 0, 0])).unwrap();
    assert_eq!(call(&mut m, "CreateShaderResourceView", &[u64::from(texture), HEAP + 0x600, HEAP + 0x700]), S_OK);
    object_at(&mut m, HEAP + 0x700);
    assert_eq!(call(&mut m, "CreateRenderTargetView", &[u64::from(texture), 0, HEAP + 0x708]), S_OK);
    object_at(&mut m, HEAP + 0x708);
    // The immediate context, 8 bytes.
    m.write_u64_at(HEAP + 0x800, u64::MAX).unwrap();
    assert_eq!(call(&mut m, "GetImmediateContext", &[HEAP + 0x800]), 0);
    assert_eq!(object_at(&mut m, HEAP + 0x800), context);
    low_half_untouched(&m);
}

#[test]
fn states_layouts_queries_and_the_checks_are_read_and_written_whole() {
    let (ctx, mut m) = x64();
    let (device, _) = super::super::create_device(&ctx, &mut m, 0);
    let call = |m: &mut High, method: &str, args: &[u64]| {
        let mut all = vec![u64::from(device)];
        all.extend(args);
        invoke(&ctx, m, Kind::Device, method, &all)
    };
    // A blend state's description at the heap's start: the object keeps it.
    let mut blend = vec![0u8; 264];
    blend[8..12].copy_from_slice(&1u32.to_le_bytes());
    blend[36] = 0xF;
    m.write_bytes_at(HEAP, &blend).unwrap();
    assert_eq!(call(&mut m, "CreateBlendState", &[HEAP, HEAP + 0x200]), S_OK);
    let state = object_at(&mut m, HEAP + 0x200);
    assert!(matches!(object(&ctx, state), Some(Object::Blend(_, desc)) if desc == blend));
    // D3D11_QUERY_DESC { EVENT (0), 0 } up there.
    m.write_bytes_at(HEAP + 0x300, &words(&[0, 0])).unwrap();
    assert_eq!(call(&mut m, "CreateQuery", &[HEAP + 0x300, HEAP + 0x308]), S_OK);
    object_at(&mut m, HEAP + 0x308);
    // An input layout: two elements, their names above 4 GiB.
    m.write_bytes_at(HEAP + 0x1000, b"POSITION\0").unwrap();
    m.write_bytes_at(HEAP + 0x1010, b"COLOR\0").unwrap();
    for (i, (name, format, offset)) in [(HEAP + 0x1000, 6u32, 0u32), (HEAP + 0x1010, 28, 12)].into_iter().enumerate() {
        let at = HEAP + 0x400 + 32 * i as u64;
        m.write_u64_at(at, name).unwrap();
        m.write_bytes_at(at + 8, &words(&[0, format, 0, offset, 0, 0])).unwrap();
    }
    m.write_bytes_at(HEAP + 0x500, b"not a shader").unwrap();
    assert_eq!(call(&mut m, "CreateInputLayout", &[HEAP + 0x400, 2, HEAP + 0x500, 12, HEAP + 0x600]), S_OK);
    let Some(Object::InputLayout(elements)) = object(&ctx, object_at(&mut m, HEAP + 0x600)) else { panic!("no input layout") };
    let names: Vec<(String, u32, u32)> = elements.iter().map(|e| (e.name.clone(), e.format, e.offset)).collect();
    assert_eq!(names, [("POSITION".to_string(), 6, 0), ("COLOR".to_string(), 28, 12)]);
    // A shader that is none: refused, its out 0 in all 8 bytes.
    m.write_u64_at(HEAP + 0x700, u64::MAX).unwrap();
    assert_eq!(call(&mut m, "CreateVertexShader", &[HEAP + 0x500, 12, 0, HEAP + 0x700]), E_INVALIDARG);
    assert_eq!(m.read_u64_at(HEAP + 0x700), Some(0));
    // The checks' outs.
    let rgba = format::R8G8B8A8_UNORM;
    m.write_u32_at(HEAP + 0x800, 0).unwrap();
    assert_eq!(call(&mut m, "CheckFormatSupport", &[u64::from(rgba), HEAP + 0x800]), S_OK);
    assert_eq!(m.read_u32_at(HEAP + 0x800), Some(format_support(rgba)));
    assert_eq!(call(&mut m, "CheckMultisampleQualityLevels", &[u64::from(rgba), 1, HEAP + 0x808]), S_OK);
    assert_eq!(m.read_u32_at(HEAP + 0x808), Some(1));
    // D3D11_FEATURE_FORMAT_SUPPORT: the format read, its support written.
    m.write_bytes_at(HEAP + 0x900, &words(&[rgba, 0])).unwrap();
    assert_eq!(call(&mut m, "CheckFeatureSupport", &[2, HEAP + 0x900, 8]), S_OK);
    assert_eq!(m.read_u32_at(HEAP + 0x904), m.read_u32_at(HEAP + 0x800));
    low_half_untouched(&m);
}
