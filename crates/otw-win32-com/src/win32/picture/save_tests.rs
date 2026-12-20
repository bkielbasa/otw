//! Tests of SaveAsFile and IPersistStream.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::gfx::Surface;
use crate::win32::nt6::testing::Sparse;
use super::test_helpers::{APM, DESC, GIF4, VALUE, bmp, call, create, icon_file, load, persist, pictdesc, setup, u32_at, value};

// ── Saving (#648), transparency and OleLoadPictureEx (#649) ──

/// An OTW stream over nothing: what is written goes in it.
fn sink_stream(ctx: &ApiContext, m: &mut Sparse) -> u64 {
    u64::from(crate::win32::storage::stream_on_bytes(ctx, m, Vec::new()))
}

fn stream_data(ctx: &ApiContext, m: &mut Sparse, stream: u64) -> Vec<u8> {
    crate::win32::storage::stream_bytes(ctx, m, stream as u32).unwrap()
}

/// SaveAsFile(stream, mem_copy, &size): its HRESULT, the size given
/// back (-1 untouched) and the stream's bytes.
fn save_as_file(ctx: &ApiContext, m: &mut Sparse, picture: u64, mem_copy: bool) -> (u64, i32, Vec<u8>) {
    let stream = sink_stream(ctx, m);
    m.write_u32(VALUE as u32, u32::MAX).unwrap();
    let hr = call(ctx, m, "Picture_SaveAsFile", &[picture, stream, u64::from(mem_copy), VALUE]);
    (hr, u32_at(m, VALUE) as i32, stream_data(ctx, m, stream))
}

/// GetSizeMax: its HRESULT and the size.
fn size_max(ctx: &ApiContext, m: &mut Sparse, persist: u64) -> (u64, u64) {
    m.write_bytes(VALUE as u32, &[0xEE; 8]).unwrap();
    let hr = call(ctx, m, "PicturePersist_GetSizeMax", &[persist, VALUE]);
    (hr, u64::from_le_bytes(m.read_bytes(VALUE as u32, 8).unwrap().try_into().unwrap()))
}

/// IPersistStream::Save into a new stream: its HRESULT and bytes.
fn save(ctx: &ApiContext, m: &mut Sparse, persist: u64) -> (u64, Vec<u8>) {
    let stream = sink_stream(ctx, m);
    let hr = call(ctx, m, "PicturePersist_Save", &[persist, stream, 1]);
    (hr, stream_data(ctx, m, stream))
}

#[test]
fn a_picture_made_from_a_handle_saves_as_windows_writes_its_type() {
    // Wine's test_load_save_bmp, _dib, _emf and _empty_picture.
    for ptr in [4, 8] {
        let (ctx, mut m) = setup(ptr);
        // A 1 x 1 monochrome bitmap: a 66-byte BMP (14 + 40 + two
        // colours + one row), 74 with the "lt" header.
        let bitmap = gdi::insert_bitmap(&ctx, Surface::new(1, 1, 1));
        pictdesc(&mut m, PICTYPE_BITMAP, u64::from(bitmap), 0, (0, 0));
        let (_, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
        let (hr, size, bytes) = save_as_file(&ctx, &mut m, picture, true);
        assert_eq!((hr, size, bytes.len()), (S_OK, 66, 66));
        assert_eq!((&bytes[..2], u32::from_le_bytes(bytes[2..6].try_into().unwrap()), u32::from_le_bytes(bytes[10..14].try_into().unwrap())), (&b"BM"[..], 66, 62));
        assert_eq!(save_as_file(&ctx, &mut m, picture, false), (E_FAIL, -1, Vec::new()), "no memory copy: none to write");
        let stream = persist(&ctx, &mut m, picture);
        assert_eq!(size_max(&ctx, &mut m, stream), (S_OK, 74));
        let (hr, saved) = save(&ctx, &mut m, stream);
        assert_eq!(hr, S_OK);
        assert_eq!((&saved[..4], u32::from_le_bytes(saved[4..8].try_into().unwrap()), &saved[8..]), (&b"lt\0\0"[..], 66, &bytes[..]));
        assert_eq!(call(&ctx, &mut m, "PicturePersist_GetSizeMax", &[stream, 0]), E_INVALIDARG);
        m.write_bytes(VALUE as u32, &[0; 16]).unwrap();
        assert_eq!(call(&ctx, &mut m, "PicturePersist_GetClassID", &[stream, VALUE]), S_OK);
        assert_eq!(m.read_bytes(VALUE as u32, 16).unwrap(), CLSID_STDPICTURE);
        call(&ctx, &mut m, "PicturePersist_Release", &[stream]);
        call(&ctx, &mut m, "Picture_Release", &[picture]);
        // DIB sections of 4 to 32 bits: 16 and 32 written as 24
        // (test_load_save_dib).
        for bits in [4u16, 8, 16, 24, 32] {
            // (Wine's: a 1 x 1 section, its colours 0xAA.)
            let mut info = Vec::new();
            for v in [40u32, 1, 1] {
                info.extend(v.to_le_bytes());
            }
            info.extend(1u16.to_le_bytes());
            info.extend(bits.to_le_bytes());
            info.extend([0u8; 24]);
            info.extend([0xAA; 1024]);
            m.write_bytes(0x3000, &info).unwrap();
            let bitmap = gdi::dispatch(&ctx, &mut m, &ImportName::ByName("CreateDIBSection".into()), &[0, 0x3000, 0, 0x3800, 0, 0]).unwrap().value;
            assert_ne!(bitmap, 0);
            pictdesc(&mut m, PICTYPE_BITMAP, u64::from(bitmap), 0, (0, 0));
            let (_, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, true);
            let (hr, size, bytes) = save_as_file(&ctx, &mut m, picture, true);
            let colours = if bits <= 8 { 4 << bits } else { 0 };
            assert_eq!((hr, size), (S_OK, 14 + 40 + colours + 4), "{bits} bits");
            assert_eq!(u16::from_le_bytes([bytes[28], bytes[29]]), if bits <= 8 { bits } else { 24 }, "{bits} bits");
            call(&ctx, &mut m, "Picture_Release", &[picture]);
        }
        // An empty enhanced metafile: its 128 bytes as they are.
        let dc = crate::win32::dispatch_with_memory(&ctx, &mut m, "GDI32.dll", &ImportName::ByName("CreateEnhMetaFileA".into()), &[0, 0, 0, 0], 0).unwrap().value;
        let emf = crate::win32::dispatch_with_memory(&ctx, &mut m, "GDI32.dll", &ImportName::ByName("CloseEnhMetaFile".into()), &[dc], 0).unwrap().value;
        pictdesc(&mut m, PICTYPE_ENHMETAFILE, u64::from(emf), 0, (0, 0));
        let (_, picture) = create(&ctx, &mut m, DESC, IID_IPICTURE, true);
        let (hr, size, bytes) = save_as_file(&ctx, &mut m, picture, true);
        assert_eq!((hr, size), (S_OK, 128));
        assert_eq!((bytes[0], &bytes[40..44]), (1, &b" EMF"[..]));
        assert_eq!(save_as_file(&ctx, &mut m, picture, false).0, E_FAIL);
        call(&ctx, &mut m, "Picture_Release", &[picture]);
        // PICTYPE_NONE: nothing written; Save an "lt" header of 0.
        pictdesc(&mut m, PICTYPE_NONE, 0, 0, (0, 0));
        let (_, none) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
        assert_eq!(save_as_file(&ctx, &mut m, none, true), (S_OK, -1, Vec::new()));
        assert_eq!(save_as_file(&ctx, &mut m, none, false), (S_OK, -1, Vec::new()));
        let stream = persist(&ctx, &mut m, none);
        assert_eq!(size_max(&ctx, &mut m, stream), (S_OK, 8));
        assert_eq!(save(&ctx, &mut m, stream), (S_OK, b"lt\0\0\0\0\0\0".to_vec()));
        call(&ctx, &mut m, "PicturePersist_Release", &[stream]);
        call(&ctx, &mut m, "Picture_Release", &[none]);
    }
}

#[test]
fn a_loaded_picture_saves_its_own_bytes_until_it_changes() {
    for ptr in [4, 8] {
        let (ctx, mut m) = setup(ptr);
        // A GIF loaded with KeepOriginalFormat (fRunmode FALSE): the
        // GIF back, with or without a memory copy.
        let (_, gif) = load(&ctx, &mut m, &GIF4, 0, false);
        assert_eq!(save_as_file(&ctx, &mut m, gif, true), (S_OK, GIF4.len() as i32, GIF4.to_vec()));
        assert_eq!(save_as_file(&ctx, &mut m, gif, false), (S_OK, GIF4.len() as i32, GIF4.to_vec()));
        let stream = persist(&ctx, &mut m, gif);
        assert_eq!(size_max(&ctx, &mut m, stream), (S_OK, GIF4.len() as u64 + 8));
        assert_eq!(call(&ctx, &mut m, "PicturePersist_IsDirty", &[stream]), S_FALSE);
        // Changed: the bitmap written as a BMP; no memory copy fails.
        assert_eq!(call(&ctx, &mut m, "Picture_PictureChanged", &[gif]), S_OK);
        assert_eq!(call(&ctx, &mut m, "PicturePersist_IsDirty", &[stream]), S_OK);
        let (hr, size, bytes) = save_as_file(&ctx, &mut m, gif, true);
        assert_eq!((hr, size, &bytes[..2]), (S_OK, 14 + 40 + 16, &b"BM"[..]), "2 x 2, 24-bit");
        assert_eq!(save_as_file(&ctx, &mut m, gif, false).0, E_FAIL);
        assert_eq!(save(&ctx, &mut m, stream).0, S_OK);
        assert_eq!(call(&ctx, &mut m, "PicturePersist_IsDirty", &[stream]), S_FALSE, "Save with fClearDirty");
        call(&ctx, &mut m, "PicturePersist_Release", &[stream]);
        call(&ctx, &mut m, "Picture_Release", &[gif]);
        // fRunmode TRUE: no KeepOriginalFormat, a BMP.
        let (_, gif) = load(&ctx, &mut m, &GIF4, 0, true);
        assert_eq!(&save_as_file(&ctx, &mut m, gif, true).2[..2], b"BM");
        call(&ctx, &mut m, "Picture_Release", &[gif]);
        // A placeable metafile and an icon file: back as they were.
        for bytes in [APM.to_vec(), icon_file()] {
            let (_, picture) = load(&ctx, &mut m, &bytes, 0, false);
            assert_eq!(save_as_file(&ctx, &mut m, picture, true).2, bytes);
            call(&ctx, &mut m, "Picture_Release", &[picture]);
        }
    }
}

#[test]
fn icons_and_metafiles_made_from_handles_save_as_files_that_load_again() {
    for ptr in [4, 8] {
        let (ctx, mut m) = setup(ptr);
        // An icon: an .ico of one image (Wine's serializeIcon).
        let (_, loaded) = load(&ctx, &mut m, &icon_file(), 0, true);
        let (_, handle) = value(&ctx, &mut m, loaded, "Picture_get_Handle");
        pictdesc(&mut m, PICTYPE_ICON, u64::from(handle), 0, (0, 0));
        let (_, icon) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
        let (hr, _, ico) = save_as_file(&ctx, &mut m, icon, true);
        assert_eq!(hr, S_OK);
        assert_eq!(&ico[..8], [0, 0, 1, 0, 1, 0, 2, 2], "one 2 x 2 icon");
        let (hr, again) = load(&ctx, &mut m, &ico, 0, true);
        assert_eq!(hr, S_OK);
        assert_eq!(value(&ctx, &mut m, again, "Picture_get_Type"), (S_OK, PICTYPE_ICON as u32));
        let (_, copy) = value(&ctx, &mut m, again, "Picture_get_Handle");
        {
            let shared = ctx.shared.borrow();
            assert_eq!(shared.gui.icons.get(&copy).unwrap().large.pixels, shared.gui.icons.get(&handle).unwrap().large.pixels, "the same pixels");
        }
        for p in [again, icon, loaded] {
            call(&ctx, &mut m, "Picture_Release", &[p]);
        }
        // A Windows metafile: a placeable one, its box the picture's
        // size at 1440 a inch.
        let (_, apm) = load(&ctx, &mut m, &APM, 0, true);
        let (_, handle) = value(&ctx, &mut m, apm, "Picture_get_Handle");
        pictdesc(&mut m, PICTYPE_METAFILE, u64::from(handle), 0, (1323, 1667));
        let (_, meta) = create(&ctx, &mut m, DESC, IID_IPICTURE, false);
        let (hr, _, file) = save_as_file(&ctx, &mut m, meta, true);
        assert_eq!(hr, S_OK);
        assert_eq!(crate::win32::wmf::placeable(&file), Some(([0, 0, 750, 945], 1440)));
        assert_eq!(&file[22..], &APM[22..]);
        let (hr, again) = load(&ctx, &mut m, &file, 0, true);
        assert_eq!(hr, S_OK);
        assert_eq!((value(&ctx, &mut m, again, "Picture_get_Width").1, value(&ctx, &mut m, again, "Picture_get_Height").1), (1323, 1667));
        for p in [again, meta, apm] {
            call(&ctx, &mut m, "Picture_Release", &[p]);
        }
    }
}

#[test]
fn ipersiststream_load_makes_a_picture_of_a_stream() {
    // Wine's OleLoadPicture is IPersistStream::Load into an empty
    // picture: the same here, the old handle let go.
    for ptr in [4, 8] {
        let (ctx, mut m) = setup(ptr);
        let (_, picture) = create(&ctx, &mut m, 0, IID_IPICTURE, true);
        assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Type"), (S_OK, PICTYPE_UNINITIALIZED as u16 as u32));
        let stream = persist(&ctx, &mut m, picture);
        let source = crate::win32::storage::stream_on_bytes(&ctx, &mut m, bmp());
        assert_eq!(call(&ctx, &mut m, "PicturePersist_Load", &[stream, u64::from(source)]), S_OK);
        assert_eq!(value(&ctx, &mut m, picture, "Picture_get_Type"), (S_OK, PICTYPE_BITMAP as u32));
        let (_, first) = value(&ctx, &mut m, picture, "Picture_get_Handle");
        let source = crate::win32::storage::stream_on_bytes(&ctx, &mut m, GIF4.to_vec());
        assert_eq!(call(&ctx, &mut m, "PicturePersist_Load", &[stream, u64::from(source)]), S_OK);
        assert!(ctx.shared.borrow().gdi.bitmap_surface(first).is_none(), "the BMP's bitmap deleted");
        assert_eq!(save_as_file(&ctx, &mut m, picture, true).2, GIF4.to_vec());
        assert_eq!(call(&ctx, &mut m, "PicturePersist_Load", &[stream, 0]), E_POINTER);
        call(&ctx, &mut m, "PicturePersist_Release", &[stream]);
        assert_eq!(call(&ctx, &mut m, "Picture_Release", &[picture]), 0);
    }
}
