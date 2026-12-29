//! Tests of 32-bit programs' calls (#207): stack slots, floats, and callbacks above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::core_tests::Sink;
use crate::win32::nt6::testing::Sparse;

// ── 32-bit programs (#207) ──

/// A 32-bit program's call through the system call interface, as its
/// vtable's thunk makes it: the result and the stack slots removed.
pub(super) fn call32(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> (u32, usize) {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let import = ImportName::ByName(name.into());
    let count = SystemCalls::arg_count(ctx, "DWrite.dll", &import).unwrap_or_else(|| panic!("{name}: no 32-bit implementation"));
    assert_eq!(count, args.len(), "{name}'s stack slots");
    let outcome = SystemCalls::call(ctx, memory, "DWrite.dll", &import, &Args::narrow(args), 0).unwrap_or_else(|| panic!("{name}: not handled"));
    (outcome.value, outcome.arg_count)
}

pub(super) const OK: u32 = S_OK as u32;

#[test]
fn every_method_has_its_32_bit_stack_slots() {
    // stdcall: the callee removes `this` and its arguments, so each
    // count must be the prototype's exactly (the 64-bit path's 10 for
    // all would wreck a 32-bit caller's stack).
    for name in entry_names() {
        assert!(arg_count32(&name).is_some(), "{name}");
    }
    for (name, slots) in [
        ("DWriteCreateFactory", 3),
        ("DW_Factory_QueryInterface", 3),
        ("DW_Factory_Release", 1),
        ("DW_Factory_GetSystemFontCollection", 3),
        ("DW_Factory_CreateFontFace", 7),
        ("DW_Factory_CreateCustomRenderingParams", 7),
        ("DW_Factory_CreateGlyphRunAnalysis", 9),
        ("DW_Factory_CreateGlyphRunAnalysis2", 10),
        ("DW_Factory_CreateGlyphRunAnalysis3", 10),
        ("DW_Collection_FindFamilyName", 4),
        ("DW_Family_GetFirstMatchingFont", 5),
        ("DW_Font_GetInformationalStrings", 4),
        ("DW_Font_GetMetrics", 2),
        ("DW_Strings_GetString", 4),
        ("DW_Face_TryGetFontTable", 6),
        ("DW_Face_GetGlyphRunOutline", 9),
        ("DW_Face_GetGdiCompatibleGlyphMetrics", 9),
        ("DW_Loader_GetFilePathFromKey", 5),
        // Two UINT64s by value: two slots each.
        ("DW_Stream_ReadFileFragment", 7),
        ("DW_Params_GetGamma", 1),
        ("DW_Interop_ConvertFontToLOGFONT", 4),
        ("DW_Fallback_MapCharacters", 12),
    ] {
        assert_eq!(arg_count32(name), Some(slots), "{name}");
        let import = crate::kernel::pe::ImportName::ByName(name.into());
        assert_eq!(crate::win32::arg_count("dwrite.dll", &import), Some(slots), "{name} through the 32-bit tables");
    }
    assert_eq!(arg_count32("DW_Factory_NoSuchMethod"), None);
    assert_eq!(arg_count32("DW_Params_GetFiles"), None);
}

#[test]
fn a_64_bit_argument_takes_two_slots() {
    assert_eq!(widen32("DW_Stream_ReadFileFragment", &[0x10, 0x20, 0x34, 0x1, 0x8, 0, 0x30]), [0x10, 0x20, 0x1_0000_0034, 0x8, 0x30]);
    assert_eq!(widen32("DW_Face_GetMetrics", &[0x10, 0x20]), [0x10, 0x20]);
}

#[test]
fn a_32_bit_program_walks_the_system_font_collection() {
    // What Firefox's gfxDWriteFontList does first: the factory, the
    // system collection, each family's names and fonts, a font's
    // face and its tables. Objects hold a 4-byte vtable pointer, the
    // vtables 4-byte entries, and every pointer written is 4 bytes.
    let db = fonts::db();
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let _ = m.write_bytes(0x100, &[0xEE; 64]);
    assert_eq!(call32(&ctx, &mut m, "DWriteCreateFactory", &[0, 0x50, 0x100]), (OK, 3));
    let factory = m.read_u32(0x100).unwrap();
    assert_ne!(factory, 0);
    assert_eq!(m.read_u32(0x104), Some(0xEEEE_EEEE), "a 4-byte pointer");
    let vtable = ctx.shared.borrow().ext.get::<State>().vtables[&Kind::Factory];
    assert_eq!(m.read_u32(factory), Some(vtable));
    assert_eq!(call32(&ctx, &mut m, "DW_Factory_GetSystemFontCollection", &[factory, 0x104, 0]), (OK, 3));
    let collection = m.read_u32(0x104).unwrap();
    assert_eq!(m.read_u32(0x108), Some(0xEEEE_EEEE));
    let (families, _) = call32(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]);
    assert_eq!(families as usize, db.families.len());
    assert!(families > 0);
    assert_eq!(call32(&ctx, &mut m, "DW_Collection_GetFontFamily", &[collection, 0, 0x108]), (OK, 3));
    let family = m.read_u32(0x108).unwrap();
    assert_eq!(call32(&ctx, &mut m, "DW_Family_GetFamilyNames", &[family, 0x10C]), (OK, 2));
    let names = m.read_u32(0x10C).unwrap();
    assert_eq!(call32(&ctx, &mut m, "DW_Strings_GetStringLength", &[names, 0, 0x110]), (OK, 3));
    let length = m.read_u32(0x110).unwrap();
    assert_eq!(call32(&ctx, &mut m, "DW_Strings_GetString", &[names, 0, 0x400, length + 1]), (OK, 4));
    assert_eq!(crate::win32::nt6::testing::read_wide(&mut m, 0x400), db.families[0].name);
    assert_eq!(call32(&ctx, &mut m, "DW_Family_GetFont", &[family, 0, 0x114]), (OK, 3));
    let font = m.read_u32(0x114).unwrap();
    assert_eq!(call32(&ctx, &mut m, "DW_Font_GetMetrics", &[font, 0x500]), (OK, 2));
    assert_eq!(m.read_bytes(0x500, 2).unwrap(), db.faces[db.families[0].faces[0]].units_per_em.to_le_bytes());
    assert_eq!(call32(&ctx, &mut m, "DW_Font_CreateFontFace", &[font, 0x118]), (OK, 2));
    let face = m.read_u32(0x118).unwrap();
    // (tag, &data, &size, &context, &exists)
    let tag = u32::from_le_bytes(*b"head");
    assert_eq!(call32(&ctx, &mut m, "DW_Face_TryGetFontTable", &[face, tag, 0x120, 0x124, 0x128, 0x12C]), (OK, 6));
    let (data, size, exists) = (m.read_u32(0x120).unwrap(), m.read_u32(0x124).unwrap(), m.read_u32(0x12C).unwrap());
    assert_eq!((exists, m.read_u32(0x128).unwrap()), (1, data), "four bytes each, none over the next");
    assert_eq!(size, 54);
    assert_eq!(call32(&ctx, &mut m, "DW_Face_ReleaseFontTable", &[face, data]), (0, 2));
    // The GDI interop's LOGFONT of the font.
    assert_eq!(call32(&ctx, &mut m, "DW_Factory_GetGdiInterop", &[factory, 0x130]), (OK, 2));
    let interop = m.read_u32(0x130).unwrap();
    assert_eq!(call32(&ctx, &mut m, "DW_Interop_ConvertFontToLOGFONT", &[interop, font, 0x600, 0x134]), (OK, 4));
    assert_eq!(crate::win32::nt6::testing::read_wide(&mut m, 0x600 + 28), db.families[0].name);
}

#[test]
fn a_32_bit_files_stream_takes_its_64_bit_arguments_in_two_slots() {
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let db = fonts::db();
    let file = db.files.iter().position(|f| f.embedded.is_some()).expect("the caption font");
    let stream = new_object(&ctx, &mut m, SYSTEM, Object::Stream(file));
    // The file's copy in the process (a Sparse memory maps nothing).
    ctx.shared.borrow_mut().ext.get_mut::<State>().file_views.insert((SYSTEM, file), 0x10000);
    // (&start, offset, size, &context): seven slots removed.
    assert_eq!(call32(&ctx, &mut m, "DW_Stream_ReadFileFragment", &[stream, 0x100, 4, 0, 8, 0, 0x104]), (OK, 7));
    assert_eq!(m.read_u32(0x100), Some(0x10004));
    let past = db.files[file].size as u32;
    assert_eq!(call32(&ctx, &mut m, "DW_Stream_ReadFileFragment", &[stream, 0x100, past, 0, 8, 0, 0x104]), (E_FAIL as u32, 7));
    // The high half counts: 4 GiB on is past the end.
    assert_eq!(call32(&ctx, &mut m, "DW_Stream_ReadFileFragment", &[stream, 0x100, 4, 1, 8, 0, 0x104]), (E_FAIL as u32, 7));
    assert_eq!(call32(&ctx, &mut m, "DW_Stream_ReadFileFragment", &[stream, 0x100, 4, 0, 8, 1, 0x104]), (E_FAIL as u32, 7));
    assert_eq!(call32(&ctx, &mut m, "DW_Stream_GetFileSize", &[stream, 0x200]), (OK, 2));
    assert_eq!(m.read_u64(0x200), Some(db.files[file].size));
}

#[test]
fn a_32_bit_glyph_run_has_4_byte_pointers() {
    // DWRITE_GLYPH_RUN: fontFace, fontEmSize, glyphCount,
    // glyphIndices, glyphAdvances, glyphOffsets at 0, 4, 8, 12, 16, 20.
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let db = fonts::db();
    let face_index = (0..db.faces.len()).find(|&f| db.face_data(f).glyph_index(u32::from('H')) != 0).expect("a font with an H");
    let face = face_object(&ctx, &mut m, SYSTEM, face_index, 0);
    let glyph = db.face_data(face_index).glyph_index(u32::from('H'));
    let _ = m.write_u32(0x300, face);
    let _ = m.write_u32(0x304, 32.0f32.to_bits());
    let _ = m.write_u32(0x308, 1);
    let _ = m.write_u32(0x30C, 0x340);
    let _ = m.write_bytes(0x340, &glyph.to_le_bytes());
    let analysis = analyse(&ctx, &mut m, 0x300, 1.0, 0, 5, (0.0, 0.0));
    let Some(Object::Analysis { rendered, .. }) = analysis else { panic!("no analysis") };
    assert!(rendered.right > rendered.left, "an H 32 DIPs high has ink");
    assert!(rendered.bottom - rendered.top > 10, "{}..{}", rendered.top, rendered.bottom);
}

#[test]
fn a_32_bit_programs_floats_come_on_the_stack_and_go_back_in_eax() {
    // (gamma, contrast, cleartype level, geometry, mode, &params): the
    // FLOATs in their own stack slots.
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    call32(&ctx, &mut m, "DWriteCreateFactory", &[0, 0x50, 0x100]);
    let factory = m.read_u32(0x100).unwrap();
    let args = [factory, 2.2f32.to_bits(), 0.75f32.to_bits(), 0.5f32.to_bits(), 2, 3, 0x200];
    assert_eq!(call32(&ctx, &mut m, "DW_Factory_CreateCustomRenderingParams", &args), (OK, 7));
    let params = m.read_u32(0x200).unwrap();
    // The bits in EAX, for the vtable entry's code to load onto the
    // x87 stack; `this` removed.
    assert_eq!(call32(&ctx, &mut m, "DW_Params_GetGamma", &[params]), (2.2f32.to_bits(), 1));
    assert_eq!(call32(&ctx, &mut m, "DW_Params_GetEnhancedContrast", &[params]), (0.75f32.to_bits(), 1));
    assert_eq!(call32(&ctx, &mut m, "DW_Params_GetClearTypeLevel", &[params]), (0.5f32.to_bits(), 1));
    assert_eq!(call32(&ctx, &mut m, "DW_Params_GetPixelGeometry", &[params]), (2, 1));
    assert_eq!(call32(&ctx, &mut m, "DW_Params_GetRenderingMode", &[params]), (3, 1));
    assert!(native32("DW_Params_GetGamma").is_some());
    assert!(native32("DW_Params_GetPixelGeometry").is_none());
}

#[test]
fn the_float_getters_code_calls_its_system_call_and_returns_with_ret_4() {
    let code = RESULT_FLOAT_THIS;
    // The call's target is the closing jmp.
    let call_end = 9;
    let displacement = i32::from_le_bytes(code[5..9].try_into().unwrap()) as usize;
    assert_eq!(call_end + displacement, code.len() - 5);
    assert_eq!(code[call_end + displacement], 0xE9);
    assert_eq!(&code[code.len() - 8..code.len() - 5], &[0xC2, 0x04, 0x00], "ret 4: the caller's `this`");
}

#[cfg(feature = "emulator")]
#[test]
fn a_float_getter_leaves_its_result_on_the_x87_stack() {
    use unicorn_engine::{unicorn_const::{Arch, Mode}, Prot, RegisterX86 as Reg, Unicorn};
    const CODE: u64 = 0x10000;
    const THUNK: u64 = 0x18000;
    const RETURN: u64 = 0x18800;
    const DATA: u64 = 0x20000;
    const STACK: u64 = 0x40000;
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
    for (base, size) in [(CODE, 0x10000), (DATA, 0x1000), (STACK, 0x1000)] {
        uc.mem_map(base, size, Prot::ALL).unwrap();
    }
    let native = native32("DW_Params_GetGamma").unwrap();
    uc.mem_write(CODE, &crate::kernel::syscall::placed(native, CODE, THUNK)).unwrap();
    // The system call: 2.5 in EAX, its copy of `this` removed.
    let mut thunk = vec![0xB8];
    thunk.extend(2.5f32.to_bits().to_le_bytes());
    thunk.extend([0xC2, 0x04, 0x00]);
    uc.mem_write(THUNK, &thunk).unwrap();
    // The caller: fstp dword [DATA]; hlt.
    let mut after = vec![0xD9, 0x1D];
    after.extend((DATA as u32).to_le_bytes());
    after.push(0xF4);
    uc.mem_write(RETURN, &after).unwrap();
    let sp = STACK + 0x800;
    let mut frame = (RETURN as u32).to_le_bytes().to_vec();
    frame.extend(0x1234u32.to_le_bytes());
    uc.mem_write(sp, &frame).unwrap();
    uc.reg_write(Reg::ESP, sp).unwrap();
    let _ = uc.emu_start(CODE, 0, 0, 1000);
    let mut bytes = [0u8; 4];
    uc.mem_read(DATA, &mut bytes).unwrap();
    assert_eq!(f32::from_le_bytes(bytes), 2.5);
    assert_eq!(uc.reg_read(Reg::ESP).unwrap(), sp + 8, "the return address and `this` removed");
}

#[test]
fn a_32_bit_geometry_sink_gets_the_start_point_in_two_slots() {
    let (ctx, memory) = crate::win32::nt6::testing::x86();
    let mut sink = Sink { memory, calls: Vec::new() };
    // The sink at 0x100, its 4-byte vtable at 0x200; methods "at" their
    // slot numbers.
    let _ = sink.write_u32(0x100, 0x200);
    for slot in 0..10u32 {
        let _ = sink.write_u32(0x200 + slot * 4, slot);
    }
    let figure = Figure { start: (1.5, 2.5), segments: vec![Segment::Line((3.0, 4.0))] };
    feed_sink(&ctx, &mut sink, 0x100, &[figure]);
    let slots: Vec<u32> = sink.calls.iter().map(|c| c.0).collect();
    assert_eq!(slots, [3, 5, 6, 8]);
    assert_eq!(sink.calls[1].1, [0x100, u64::from(1.5f32.to_bits()), u64::from(2.5f32.to_bits()), 0], "x and y, one slot each");
}

#[test]
fn a_64_bit_programs_sink_and_source_above_4_gib_are_called_at_their_whole_address() {
    // #271: their methods were called at the low 32 bits of their
    // addresses.
    use crate::win32::nt6::testing::{x64, Calls, HIGH};
    let (ctx, sparse) = x64();
    let mut memory = Calls::new(sparse);
    let (object, table) = (0x100u32, 0x200u32);
    memory.write_u64(object, u64::from(table)).unwrap();
    for slot in 0..9 {
        memory.write_u64(table + slot * 8, HIGH + u64::from(slot) * 0x10).unwrap();
    }
    // SetFillMode (3) of a sink given no figures.
    feed_sink(&ctx, &mut memory, object.into(), &[]);
    assert_eq!(memory.calls, vec![(HIGH + 0x30, vec![0x100, 1])]);
    // GetTextAtPosition (3) of a source: no text.
    memory.calls.clear();
    assert!(analysis_text(&ctx, &mut memory, object.into(), 0, 10).is_empty());
    assert_eq!(memory.calls.len(), 1);
    assert_eq!(memory.calls[0].0, HIGH + 0x30);
}

/// A 64-bit program's geometry sink, text analysis source and glyph run
/// on its heap above 4 GiB, their vtables too (#1666): called and read
/// at their whole addresses, the text the source points to read whole.
#[test]
fn a_64_bit_programs_objects_and_glyph_run_above_4_gib_are_used_whole() {
    use crate::win32::nt6::testing::High;
    const SINK: u64 = 0x2_0000_1000;
    const SOURCE: u64 = 0x2_0000_2000;
    const TEXT: u64 = 0x2_0000_3000;
    const RUN: u64 = 0x2_0000_4000;
    const SET_FILL_MODE: u64 = 0x3_0000_0030;
    const GET_TEXT: u64 = 0x3_0000_0130;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    m.object(SINK, 0x2_0000_1100, &[0x3_0000_0000, 0x3_0000_0010, 0x3_0000_0020, SET_FILL_MODE]);
    feed_sink(&ctx, &mut m, SINK, &[]);
    assert_eq!(m.take_calls(), [(SET_FILL_MODE, vec![SINK, 1])]);
    // GetTextAtPosition(this, position, &text, &length): the text pointer
    // it gives is above 4 GiB too.
    m.object(SOURCE, 0x2_0000_2100, &[0x3_0000_0100, 0x3_0000_0110, 0x3_0000_0120, GET_TEXT]);
    m.answers.push((GET_TEXT, 2, TEXT));
    m.answers.push((GET_TEXT, 3, 2));
    let _ = m.write_bytes_at(TEXT, &[b'a', 0, b'b', 0]);
    assert_eq!(analysis_text(&ctx, &mut m, SOURCE, 0, 2), "ab".encode_utf16().collect::<Vec<_>>());
    let calls = m.take_calls();
    assert_eq!(calls.iter().map(|c| (c.0, c.1[0])).collect::<Vec<_>>(), [(GET_TEXT, SOURCE)]);
    // A DWRITE_GLYPH_RUN above 4 GiB: its face (OTW's) and indices read
    // whole.
    let db = fonts::db();
    let face_index = (0..db.faces.len()).find(|&f| db.face_data(f).glyph_index(u32::from('H')) != 0).expect("a font with an H");
    let face = face_object(&ctx, &mut m, SYSTEM, face_index, 0);
    let glyph = db.face_data(face_index).glyph_index(u32::from('H'));
    let _ = m.write_bytes_at(RUN, &u64::from(face).to_le_bytes());
    let _ = m.write_bytes_at(RUN + 8, &32.0f32.to_bits().to_le_bytes());
    let _ = m.write_bytes_at(RUN + 12, &1u32.to_le_bytes());
    let _ = m.write_bytes_at(RUN + 16, &(RUN + 0x40).to_le_bytes());
    let _ = m.write_bytes_at(RUN + 0x40, &glyph.to_le_bytes());
    let Some(Object::Analysis { rendered, .. }) = analyse(&ctx, &mut m, RUN, 1.0, 0, 5, (0.0, 0.0)) else { panic!("no analysis") };
    assert!(rendered.right > rendered.left, "an H 32 DIPs high has ink");
}
