//! The D3D compiler's exports take a 64-bit program's pointers whole
//! (#2028): they cut their whole arguments (`p(N)`), so a source, its
//! macros (D3D_SHADER_MACRO: two pointers each) and the strings they
//! point at, the entry point's and the target's names, a shader's code,
//! the comments, an IID and every blob's out above 4 GiB were read and
//! written at their low halves. Each export is called as the program
//! calls it, every pointer at 0x8_0000_0000 and up; a blob's out is 8
//! bytes; nothing is written in the low 64 KiB.

use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;
const CODE: &[u8] = include_bytes!("../../../../../../otw-shader/src/dxbc/testdata/ps_colour.dxbc");

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn export(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = super::super::call(ctx, m, name, args).unwrap();
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// What the blob written 8 bytes at `at` holds.
fn blob_at(ctx: &ApiContext, m: &mut High, at: u64) -> Vec<u8> {
    let va = m.read_u64_at(at).unwrap();
    assert!(va != 0 && va < 1 << 32, "a blob, written whole at {at:#x}: {va:#x}");
    let Some(Object::Blob { data, size }) = object(ctx, va as u32) else { panic!("no blob at {at:#x}") };
    m.read_bytes_at(u64::from(data), size as usize).unwrap()
}

/// A string and its zero at `at`.
fn text(m: &mut High, at: u64, s: &str) {
    m.write_bytes_at(at, &[s.as_bytes(), &[0]].concat()).unwrap();
}

/// One D3D_SHADER_MACRO { name, value } and the null one after it at
/// `at`, the strings after them.
fn macros(m: &mut High, at: u64, name: &str, value: &str) {
    text(m, at + 0x40, name);
    text(m, at + 0x80, value);
    m.write_u64_at(at, at + 0x40).unwrap();
    m.write_u64_at(at + 8, at + 0x80).unwrap();
    m.write_bytes_at(at + 16, &[0; 16]).unwrap();
}

#[test]
fn d3d_compile_and_preprocess_read_their_source_macros_and_names_and_write_their_blobs_whole() {
    let (ctx, mut m) = x64();
    let source = "float4 main() : SV_Target { return COLOUR; }";
    text(&mut m, HEAP, source);
    macros(&mut m, HEAP + 0x100, "COLOUR", "float4(1, 0, 0, 1)");
    text(&mut m, HEAP + 0x200, "main");
    text(&mut m, HEAP + 0x210, "ps_4_0");
    m.write_bytes_at(HEAP + 0x300, &[0xEE; 16]).unwrap();
    let mut args = [HEAP, source.len() as u64, 0, HEAP + 0x100, 0, HEAP + 0x200, HEAP + 0x210, 0, 0, HEAP + 0x300, HEAP + 0x308];
    assert_eq!(export(&ctx, &mut m, "D3DCompile", &args), S_OK);
    assert_eq!(&blob_at(&ctx, &mut m, HEAP + 0x300)[..4], b"DXBC");
    assert_eq!(m.read_u64_at(HEAP + 0x308), Some(0));
    // A source that does not compile: no code (0 in 8 bytes), a message.
    let broken = "float4 main() : SV_Target { return; ";
    text(&mut m, HEAP, broken);
    args[1] = broken.len() as u64;
    assert_eq!(export(&ctx, &mut m, "D3DCompile", &args), E_FAIL);
    assert_eq!(m.read_u64_at(HEAP + 0x300), Some(0));
    assert!(blob_at(&ctx, &mut m, HEAP + 0x308).len() > 1);
    // Preprocessed with the macro up there.
    text(&mut m, HEAP + 0x400, "VALUE");
    macros(&mut m, HEAP + 0x500, "VALUE", "42");
    m.write_bytes_at(HEAP + 0x600, &[0xEE; 16]).unwrap();
    assert_eq!(export(&ctx, &mut m, "D3DPreprocess", &[HEAP + 0x400, 5, 0, HEAP + 0x500, 0, HEAP + 0x600, HEAP + 0x608]), S_OK);
    assert!(String::from_utf8_lossy(&blob_at(&ctx, &mut m, HEAP + 0x600)).contains("42"));
    assert_eq!(m.read_u64_at(HEAP + 0x608), Some(0));
    low_half_untouched(&m);
}

#[test]
fn the_code_exports_read_the_code_and_write_their_blobs_whole() {
    let (ctx, mut m) = x64();
    m.write_bytes_at(HEAP, CODE).unwrap();
    text(&mut m, HEAP + 0x1000, "from a test");
    let size = CODE.len() as u64;
    // The listing with the comments, both up there.
    assert_eq!(export(&ctx, &mut m, "D3DDisassemble", &[HEAP, size, 0x44, HEAP + 0x1000, HEAP + 0x1100]), S_OK);
    assert!(blob_at(&ctx, &mut m, HEAP + 0x1100).starts_with(b"// from a test\nps_4_0\n"));
    // The reflection through the IID up there.
    m.write_bytes_at(HEAP + 0x1200, &com::guid_bytes(com::ID3D11SHADERREFLECTION)).unwrap();
    m.write_bytes_at(HEAP + 0x1300, &[0xEE; 8]).unwrap();
    assert_eq!(export(&ctx, &mut m, "D3DReflect", &[HEAP, size, HEAP + 0x1200, HEAP + 0x1300]), S_OK);
    let reflection = m.read_u64_at(HEAP + 0x1300).unwrap();
    assert!(matches!(object(&ctx, reflection as u32), Some(Object::ShaderReflection(_))), "{reflection:#x}");
    // The container as it is, and a new blob of 16 zeros.
    assert_eq!(export(&ctx, &mut m, "D3DGetBlobPart", &[HEAP, size, 0, 0, HEAP + 0x1400]), S_OK);
    assert_eq!(blob_at(&ctx, &mut m, HEAP + 0x1400), CODE);
    assert_eq!(export(&ctx, &mut m, "D3DStripShader", &[HEAP, size, 0, HEAP + 0x1408]), S_OK);
    assert_eq!(blob_at(&ctx, &mut m, HEAP + 0x1408), CODE);
    assert_eq!(export(&ctx, &mut m, "D3DCreateBlob", &[16, HEAP + 0x1410]), S_OK);
    assert_eq!(blob_at(&ctx, &mut m, HEAP + 0x1410), [0; 16]);
    low_half_untouched(&m);
}
