//! What the picture tests share: the guest memory, the calls and the pictures' files.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

pub(super) fn setup(ptr: u32) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr == 8;
    (ctx, Sparse::new(ptr))
}

pub(super) fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    super::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name}"))
}

pub(super) fn u32_at(memory: &mut Sparse, at: u64) -> u32 {
    memory.read_u32(at as u32).unwrap()
}

pub(super) const DESC: u64 = 0x1000;
pub(super) const IID: u64 = 0x1100;
pub(super) const OUT: u64 = 0x1200;
pub(super) const VALUE: u64 = 0x1300;

/// PICTDESC as Windows lays it out for the pointer size: the union
/// at 8, its handles pointer-sized.
pub(super) fn pictdesc(memory: &mut Sparse, kind: i32, handle: u64, second: u64, extent: (i32, i32)) {
    let ptr = memory.ptr_size();
    let size = match (kind, ptr) {
        (PICTYPE_BITMAP | PICTYPE_METAFILE, 8) => 24,
        (_, 8) => 16,
        (PICTYPE_BITMAP, _) => 16,
        (PICTYPE_METAFILE, _) => 20,
        _ => 12,
    };
    memory.write_bytes(DESC as u32, &[0; 24]).unwrap();
    memory.write_u32(DESC as u32, size).unwrap();
    memory.write_u32(DESC as u32 + 4, kind as u32).unwrap();
    memory.write_ptr(DESC as u32 + 8, handle).unwrap();
    if kind == PICTYPE_METAFILE {
        memory.write_u32(DESC as u32 + 8 + ptr, extent.0 as u32).unwrap();
        memory.write_u32(DESC as u32 + 12 + ptr, extent.1 as u32).unwrap();
    } else {
        memory.write_ptr(DESC as u32 + 8 + ptr, second).unwrap();
    }
}

/// OleCreatePictureIndirect(DESC, iid, own, OUT): its HRESULT and the
/// interface.
pub(super) fn create(ctx: &ApiContext, memory: &mut Sparse, desc: u64, iid: [u8; 16], own: bool) -> (u64, u64) {
    memory.write_bytes(IID as u32, &iid).unwrap();
    memory.write_ptr(OUT as u32, 0xDEAD).unwrap();
    let hr = call(ctx, memory, "OleCreatePictureIndirect", &[desc, IID, u64::from(own), OUT]);
    (hr, memory.read_ptr(OUT as u32).unwrap())
}

/// A 2x1 24-bit `.bmp`: red, then green.
pub(super) fn bmp() -> Vec<u8> {
    let mut file = b"BM".to_vec();
    file.extend((14u32 + 40 + 8).to_le_bytes());
    file.extend([0u8; 4]);
    file.extend(54u32.to_le_bytes());
    for value in [40u32, 2, 1] {
        file.extend(value.to_le_bytes());
    }
    file.extend(1u16.to_le_bytes());
    file.extend(24u16.to_le_bytes());
    file.extend([0u8; 24]);
    file.extend([0, 0, 0xFF, 0, 0xFF, 0, 0, 0]); // BGR BGR, padded to 8
    file
}

// ── OleLoadPicture (#625): Wine's olepicture tests' pictures ──

/// Wine's 2 x 2 GIF (palette black, #3962FC, #FF1AE5, white).
pub(super) const GIF4: [u8; 42] = [
    0x47, 0x49, 0x46, 0x38, 0x37, 0x61, 0x02, 0x00, 0x02, 0x00, 0xa1, 0x00, 0x00, 0x00, 0x00, 0x00, 0x39, 0x62, 0xfc, 0xff, 0x1a, 0xe5, 0xff, 0xff, 0xff, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x02,
    0x00, 0x02, 0x00, 0x00, 0x02, 0x03, 0x14, 0x16, 0x05, 0x00, 0x3b,
];

/// Wine's placeable metafile: an empty metafile, its box 750 x 945
/// at 1440 a inch.
pub(super) const APM: [u8; 60] = [
    0xd7, 0xcd, 0xc6, 0x9a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xee, 0x02, 0xb1, 0x03, 0xa0, 0x05, 0x00, 0x00, 0x00, 0x00, 0xee, 0x53, 0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x13, 0x00, 0x00,
    0x00, 0x01, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// The start of Wine's enhanced metafile (EMF_TEXTOUT_ON_PATH_BITS):
/// its header, the frame (0, 0) - (-25, -23).
pub(super) fn emf() -> Vec<u8> {
    let mut file = vec![0u8; 108];
    file[0] = 1;
    file[4] = 0x6c;
    file[16..24].fill(0xFF);
    file[32..40].copy_from_slice(&[0xe7, 0xff, 0xff, 0xff, 0xe9, 0xff, 0xff, 0xff]);
    file[40..44].copy_from_slice(b" EMF");
    file[44..48].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    file[48..52].copy_from_slice(&0x6cu32.to_le_bytes());
    file[52] = 1;
    file
}

/// A 2 x 2 32-bit icon file: red, green / blue, white (top to bottom),
/// all opaque.
pub(super) fn icon_file() -> Vec<u8> {
    let mut dib = Vec::new();
    for v in [40u32, 2, 4] {
        dib.extend(v.to_le_bytes());
    }
    dib.extend(1u16.to_le_bytes());
    dib.extend(32u16.to_le_bytes());
    dib.extend([0u8; 24]);
    // Bottom row first (BGRA): blue, white; then red, green.
    dib.extend([0xFF, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0xFF, 0, 0xFF]);
    dib.extend([0u8; 8]); // the AND mask: two rows of 4 bytes, all shown
    let mut file = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0];
    file.extend((dib.len() as u32).to_le_bytes());
    file.extend(22u32.to_le_bytes());
    file.extend(dib);
    file
}

/// OleLoadPicture of an OTW stream over `bytes` (from `at`): its
/// HRESULT and the IPicture.
pub(super) fn load(ctx: &ApiContext, m: &mut Sparse, bytes: &[u8], at: u64, runmode: bool) -> (u64, u64) {
    let stream = crate::win32::storage::stream_on_bytes(ctx, m, bytes.to_vec());
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::storage::StorageState>().streams.get_mut(&stream).unwrap().pos = at;
    m.write_bytes(IID as u32, &IID_IPICTURE).unwrap();
    m.write_ptr(OUT as u32, 0xDEAD).unwrap();
    let hr = call(ctx, m, "OleLoadPicture", &[u64::from(stream), bytes.len() as u64, u64::from(runmode), IID, OUT]);
    (hr, m.read_ptr(OUT as u32).unwrap())
}

pub(super) fn value(ctx: &ApiContext, m: &mut Sparse, picture: u64, method: &str) -> (u64, u32) {
    m.write_u32(VALUE as u32, 0xFFFF_FFFF).unwrap();
    let hr = call(ctx, m, method, &[picture, VALUE]);
    (hr, if method == "Picture_get_Type" { u32::from(m.read_bytes(VALUE as u32, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))) } else { u32_at(m, VALUE) })
}

/// The IPersistStream of `picture`.
pub(super) fn persist(ctx: &ApiContext, m: &mut Sparse, picture: u64) -> u64 {
    m.write_bytes(IID as u32, &IID_IPERSISTSTREAM).unwrap();
    assert_eq!(call(ctx, m, "Picture_QueryInterface", &[picture, IID, OUT]), S_OK);
    m.read_ptr(OUT as u32).unwrap()
}
