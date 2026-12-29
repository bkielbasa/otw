//! Tests of font tables, metrics, the geometry sink, the factory, font fallback, the DLL registry and aliased coverage.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::wide32_tests::{OK, call32};

#[test]
fn a_faces_file_is_read_and_parsed_without_the_lock_once() {
    // Firefox's threads waited ~300 ms for its lock behind
    // TryGetFontTable reading and parsing a font file (#110).
    let db = FontDb::caption_only();
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "DW_Face_TryGetFontTable");
    let (head, length) = font_table(&ctx, &mut memory, SYSTEM, &db, 0, b"head").expect("a head table");
    assert_eq!(crate::win32::slow::take_released(), [true], "read and parsed without the lock");
    assert!(crate::kernel::lock::holding());
    assert_eq!(memory.read_bytes(head, length as usize).unwrap(), db.face_data(0).table(b"head").unwrap());
    // Parsed once, for every process: the next table needs no work.
    let (cmap, _) = font_table(&ctx, &mut memory, SYSTEM, &db, 0, b"cmap").expect("a cmap table");
    assert_ne!(cmap, head);
    assert!(crate::win32::slow::take_released().is_empty());
    // With the process's state in use, the work keeps the lock.
    let other = FontDb::caption_only();
    let shared = ctx.shared.borrow();
    let data = face_data(&ctx, &other, 0);
    drop(shared);
    assert!(data.table(b"head").is_some());
    assert!(crate::win32::slow::take_released().is_empty());
}

#[test]
fn a_faces_tables_and_axes_are_handed_out_without_reading_its_whole_file() {
    // Firefox asks every face it lists for tables, HasVariations, and
    // makes Noto Emoji's named instances: each read the font whole
    // (#1993). The face's data stays unparsed; the bytes are its file's.
    let db = committed_fonts();
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let emoji = db.families[db.family_index("Noto Emoji").expect("Noto Emoji")].faces[0];
    let (cmap, length) = font_table(&ctx, &mut memory, SYSTEM, &db, emoji, b"cmap").expect("a cmap table");
    let axes = axes_of(&ctx, &db, emoji);
    assert!(!axes.is_empty(), "Noto Emoji varies");
    assert!(db.cached_face_data(emoji).is_none(), "parsed");
    let parsed = db.face_data(emoji);
    assert_eq!(memory.read_bytes(cmap, length as usize).unwrap(), parsed.table(b"cmap").unwrap());
    assert_eq!(format!("{axes:?}"), format!("{:?}", parsed.axes()));
}

#[test]
fn a_font_table_is_copied_once_and_handed_out_again() {
    // A glyf or CFF table can be megabytes; Windows hands out a
    // pointer into the font file, valid until ReleaseFontTable (#110).
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let db = fonts::db();
    let face = db.files.iter().position(|f| f.embedded.is_some()).and_then(|file| db.faces.iter().position(|f| f.file == file)).expect("the caption font");
    let object = face_object(&ctx, &mut memory, SYSTEM, face, 0) as u64;
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u64]| super::call(&ctx, memory, name, args).and_then(|o| o.wide).unwrap();
    let get = |memory: &mut crate::win32::nt6::testing::Sparse, tag: &[u8; 4]| {
        // (tag, &data, &size, &context, &exists)
        assert_eq!(call(memory, "DW_Face_TryGetFontTable", &[object, u32::from_le_bytes(*tag) as u64, 0x100, 0x108, 0x110, 0x118]), S_OK);
        let (data, size, context, exists) = (memory.read_u64(0x100).unwrap() as u32, memory.read_u32(0x108).unwrap(), memory.read_u64(0x110).unwrap() as u32, memory.read_u32(0x118).unwrap());
        (data, size, context, exists)
    };
    let (data, size, context, exists) = get(&mut memory, b"head");
    assert_eq!((exists, context), (1, data));
    let table = db.face_data(face).table(b"head").unwrap().to_vec();
    assert_eq!(memory.read_bytes(data, size as usize).unwrap(), table);
    let copies = ctx.shared.borrow().ext.get::<State>().tables.len();
    // Released, then asked for again: the same copy, nothing new.
    assert_eq!(call(&mut memory, "DW_Face_ReleaseFontTable", &[object, context as u64]), 0);
    assert_eq!(get(&mut memory, b"head"), (data, size, context, 1));
    assert_eq!(get(&mut memory, b"head"), (data, size, context, 1));
    assert_eq!(ctx.shared.borrow().ext.get::<State>().tables.len(), copies);
    assert_eq!(memory.read_bytes(data, size as usize).unwrap(), table);
    // A table the face has not: none, and nothing copied.
    assert_eq!(get(&mut memory, b"zzzz"), (0, 0, 0, 0));
    assert_eq!(ctx.shared.borrow().ext.get::<State>().tables.len(), copies);
}

#[test]
fn glyph_metrics_are_made_a_piece_at_a_time() {
    // #350: GetDesignGlyphMetrics made count * 28 bytes before reading
    // a glyph; it goes 4096 glyphs at a time, and all of them land.
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let db = fonts::db();
    let Some(face) = (0..db.faces.len()).next() else { return };
    let object = face_object(&ctx, &mut memory, SYSTEM, face, 0) as u64;
    let (indices, out, count) = (0x10_0000u64, 0x20_0000u64, 5000u64);
    let _ = memory.write_bytes(indices as u32 + 2 * 4999, &3u16.to_le_bytes());
    let hr = super::call(&ctx, &mut memory, "DW_Face_GetDesignGlyphMetrics", &[object, indices, count, out, 0]).and_then(|o| o.wide).unwrap();
    assert_eq!(hr, S_OK);
    let data = db.face_data(face);
    let want = |glyph: u16| data.glyph_metrics(glyph).iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    assert_eq!(memory.read_bytes(out as u32, 28).unwrap(), want(0));
    assert_eq!(memory.read_bytes(out as u32 + 4096 * 28, 28).unwrap(), want(0));
    assert_eq!(memory.read_bytes(out as u32 + 4999 * 28, 28).unwrap(), want(3));
}

#[test]
fn font_metrics1_extend_the_metrics_with_the_box_and_scripts() {
    let Some(face) = fonts::db().faces.first() else { return };
    let mut head = vec![0u8; 54];
    head[36..44].copy_from_slice(&[0xFF, 0x9C, 0xFF, 0x38, 0x03, 0xE8, 0x04, 0x00]); // -100, -200, 1000, 1024
    let mut os2 = vec![0u8; 64];
    os2[10..12].copy_from_slice(&650u16.to_be_bytes()); // subscript x size
    os2[62..64].copy_from_slice(&0x80u16.to_be_bytes());
    let bytes = font_metrics1(face, Some(&head), Some(&os2), |_| 0);
    assert_eq!(bytes.len(), 48);
    let i16_at = |at: usize| i16::from_le_bytes([bytes[at], bytes[at + 1]]);
    assert_eq!([i16_at(20), i16_at(22), i16_at(24), i16_at(26)], [-100, 1024, 1000, -200]);
    assert_eq!(i16_at(32), 650, "the subscript's x size after its position");
    assert_eq!(&bytes[44..], &[1, 0, 0, 0]);
}

#[test]
fn a_logfont_finds_the_face_of_its_family() {
    // CreateFontFaceFromHdc and CreateFontFromLOGFONT pick faces so.
    let db = fonts::db();
    // A family known by its own name (some names stand for others).
    let Some(family) = db.families.iter().enumerate().find(|(i, f)| db.family_index(&f.name) == Some(*i)).map(|(_, f)| f) else {
        return; // no fonts on this machine
    };
    let mut memory = crate::win32::nt6::testing::x64().1;
    let name: Vec<u8> = family.name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_u32(0x1000 + 16, 400);
    let _ = memory.write_bytes(0x1000 + 28, &name);
    let face = face_for_logfont(&mut memory, 0x1000).expect("a face");
    assert_eq!(family_name_of(db, face, None), family.name);
}

/// Memory that notes the program code called (a geometry sink's
/// methods), with the points they were given.
pub(super) struct Sink {
    pub(super) memory: crate::win32::nt6::testing::Sparse,
    pub(super) calls: Vec<(u32, Vec<u64>, Vec<u8>)>,
}

impl GuestMemory for Sink {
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
        self.memory.ptr_size()
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        // AddLines and AddBeziers: their points, 8 bytes each.
        let points = match func {
            6 => self.memory.read_bytes(args[1] as u32, args[2] as usize * 8).unwrap_or_default(),
            7 => self.memory.read_bytes(args[1] as u32, args[2] as usize * 24).unwrap_or_default(),
            _ => Vec::new(),
        };
        self.calls.push((func, args.to_vec(), points));
        Some(0)
    }
}

#[test]
fn a_geometry_sink_hears_each_figure_with_runs_of_lines_and_beziers() {
    let (ctx, memory) = crate::win32::nt6::testing::x64();
    let mut sink = Sink { memory, calls: Vec::new() };
    // The sink object at 0x5000; its methods "at" their slot numbers.
    let (object, table) = (0x5000u32, 0x6000u32);
    let _ = sink.write_bytes(object, &(table as u64).to_le_bytes());
    for slot in 0..10u32 {
        let _ = sink.write_bytes(table + slot * 8, &(slot as u64).to_le_bytes());
    }
    let figure = Figure {
        start: (1.0, 2.0),
        segments: vec![Segment::Line((3.0, 4.0)), Segment::Line((5.0, 6.0)), Segment::Bezier((7.0, 8.0), (9.0, 10.0), (1.0, 2.0))],
    };
    feed_sink(&ctx, &mut sink, object.into(), &[figure]);
    let slots: Vec<u32> = sink.calls.iter().map(|c| c.0).collect();
    // SetFillMode, BeginFigure, AddLines (two), AddBeziers (one), EndFigure.
    assert_eq!(slots, [3, 5, 6, 7, 8]);
    assert!(sink.calls.iter().all(|c| c.1[0] == object as u64), "each called on the sink");
    let point = |x: f32, y: f32| x.to_bits() as u64 | (y.to_bits() as u64) << 32;
    assert_eq!(sink.calls[1].1[1], point(1.0, 2.0), "the start point, packed in one argument");
    assert_eq!(sink.calls[2].1[2], 2);
    let lines: Vec<u8> = [point(3.0, 4.0), point(5.0, 6.0)].iter().flat_map(|p| p.to_le_bytes()).collect();
    assert_eq!(sink.calls[2].2, lines);
    assert_eq!(sink.calls[3].1[2], 1);
    assert_eq!(sink.calls[4].1[1], 1, "closed");
}

#[test]
fn the_factory_is_also_an_idwritefactory2() {
    // Qt 6 asks for it before drawing each glyph, and warns (into a
    // program's own log: Notepad Next's) when it is missing.
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u64]| super::call(&ctx, memory, name, args).and_then(|o| o.wide).unwrap();
    assert_eq!(call(&mut memory, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
    let factory = memory.read_u64(0x100).unwrap();
    let _ = memory.write_bytes(0x200, &guid_bytes("0439fc60-ca44-4994-8dee-3a9af7b732ec"));
    assert_eq!(call(&mut memory, "DW_Factory_QueryInterface", &[factory, 0x200, 0x300]), S_OK);
    assert_eq!(memory.read_u64(0x300), Some(factory));
    // Its methods where IDWriteFactory2's are: after IUnknown's 3,
    // IDWriteFactory's 21 and IDWriteFactory1's 2.
    let slot = |name: &str| 3 + methods(Kind::Factory).iter().position(|m| *m == name).unwrap();
    assert_eq!(slot("CreateGlyphRunAnalysis"), 23);
    assert_eq!(slot("TranslateColorGlyphRun"), 28);
    assert_eq!(slot("CreateGlyphRunAnalysis2"), 30);
    // A run with no font face of OTW's: no colour runs.
    let _ = memory.write_u64(0x500, 0xEE);
    assert_eq!(call(&mut memory, "DW_Factory_TranslateColorGlyphRun", &[factory, 0, 0, 0x400, 0, 0, 0, 0, 0x500]), E_INVALIDARG);
    assert_eq!(memory.read_u64(0x500), Some(0));
}

/// OTW's committed set of fonts.
fn committed_fonts() -> FontDb {
    let dir = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("fonts");
    assert!(dir.join("LICENSES").join("FONTS.TXT").is_file(), "no fonts in {}", dir.display());
    FontDb::load(&[dir])
}

/// MapCharacters over the whole text: each run and its font's family.
fn runs(db: &FontDb, family: &str, text: &str) -> Vec<(String, Option<String>)> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut at = 0;
    let mut out = Vec::new();
    while at < units.len() {
        let (mapped, face) = map_characters(db, &|f| db.face_data(f), family, 400, 0, 5, &units[at..]);
        assert!(mapped > 0, "progress at {at}");
        out.push((String::from_utf16_lossy(&units[at..at + mapped as usize]), face.map(|f| db.faces[f].family.clone())));
        at += mapped as usize;
    }
    out
}

#[test]
fn system_font_fallback_maps_each_run_to_the_first_font_that_has_it() {
    // The same chain as GDI's SystemLink (#107).
    let db = committed_fonts();
    let some = |s: &str| Some(s.to_string());
    assert_eq!(
        runs(&db, "Segoe UI", "Hi 中文 한국어 😀"),
        [
            ("Hi ".into(), some("Selawik")),
            ("中文".into(), some("Droid Sans Fallback")),
            (" ".into(), some("Selawik")),
            ("한국어".into(), some("NanumGothic")),
            (" ".into(), some("Selawik")),
            ("😀".into(), some("Noto Emoji")),
        ]
    );
    // A CJK family: Latin from Liberation Sans; a run no font has.
    assert_eq!(runs(&db, "MS Gothic", "日本ab")[1], ("ab".into(), some("Liberation Sans")));
    assert_eq!(runs(&db, "Segoe UI", "\u{E123}\u{E124}a"), [("\u{E123}\u{E124}".into(), None), ("a".into(), some("Selawik"))]);
    // No family named, or one not there: Segoe UI's chain.
    assert_eq!(runs(&db, "", "a中"), [("a".into(), some("Selawik")), ("中".into(), some("Droid Sans Fallback"))]);
    assert_eq!(runs(&db, "No Such Font", "中")[0].1, some("Droid Sans Fallback"));
    // A variation selector stays with the character before it.
    assert_eq!(runs(&db, "Segoe UI", "中\u{FE0F}a").len(), 2);
}

/// Memory with a program's IDWriteTextAnalysisSource: GetTextAtPosition
/// gives its text in chunks of at most `chunk` units.
struct Source {
    memory: crate::win32::nt6::testing::Sparse,
    text: u32,
    length: u32,
    chunk: u32,
    calls: u32,
}

impl GuestMemory for Source {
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
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        // GetTextAtPosition(this, position, &text, &length).
        assert_eq!(func, 0x7003);
        self.calls += 1;
        let position = args[1] as u32;
        let (va, count) = if position < self.length { (self.text + position * 2, (self.length - position).min(self.chunk)) } else { (0, 0) };
        let _ = self.memory.write_bytes(args[2] as u32, &(va as u64).to_le_bytes());
        let _ = self.memory.write_u32(args[3] as u32, count);
        Some(0)
    }
}

#[test]
fn map_characters_reads_the_programs_text_source_and_answers_a_font() {
    let (ctx, memory) = crate::win32::nt6::testing::x64();
    let mut source = Source { memory, text: 0x8000, length: 5, chunk: 2, calls: 0 };
    // The source object at 0x6000, its vtable at 0x7000: slot 3 is
    // GetTextAtPosition ("at" 0x7003).
    let _ = source.write_bytes(0x6000, &0x7000u64.to_le_bytes());
    let _ = source.write_bytes(0x7000 + 3 * 8, &0x7003u64.to_le_bytes());
    let text: Vec<u8> = "ab中cd".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = source.write_bytes(0x8000, &text);
    // From position 1, four units: two calls of two units each.
    assert_eq!(analysis_text(&ctx, &mut source, 0x6000, 1, 4), "b中cd".encode_utf16().collect::<Vec<_>>());
    assert_eq!(source.calls, 2);
    assert_eq!(analysis_text(&ctx, &mut source, 0x6000, 3, 10), "cd".encode_utf16().collect::<Vec<_>>());
    // The factory's system font fallback, an IDWriteFontFallback.
    let call = |memory: &mut Source, name: &str, args: &[u64]| super::call(&ctx, memory, name, args).and_then(|o| o.wide).unwrap();
    assert_eq!(call(&mut source, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
    let factory = source.read_u64(0x100).unwrap();
    assert_eq!(call(&mut source, "DW_Factory_GetSystemFontFallback", &[factory, 0x108]), S_OK);
    let fallback = source.read_u64(0x108).unwrap();
    assert_ne!(fallback, 0);
    let _ = source.write_bytes(0x200, &guid_bytes("efa008f9-f7a1-48bf-b05c-f224713cc0ff"));
    assert_eq!(call(&mut source, "DW_Fallback_QueryInterface", &[fallback, 0x200, 0x300]), S_OK);
    assert_eq!(arg_count("DW_Fallback_MapCharacters"), Some(12));
    // MapCharacters(source, 0, 5, collection, family, weight, style,
    // stretch, &length, &font, &scale): a run, and the scale 1.
    let family: Vec<u8> = "Segoe UI\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = source.write_bytes(0x400, &family);
    assert_eq!(call(&mut source, "DW_Fallback_MapCharacters", &[fallback, 0x6000, 0, 5, 0, 0x400, 400, 0, 5, 0x500, 0x508, 0x510]), S_OK);
    let mapped = source.read_u32(0x500).unwrap();
    assert!((1..=5).contains(&mapped), "{mapped}");
    assert_eq!(source.read_u32(0x510), Some(1.0f32.to_bits()));
    // Nothing to map: no font.
    assert_eq!(call(&mut source, "DW_Fallback_MapCharacters", &[fallback, 0x6000, 9, 0, 0, 0x400, 400, 0, 5, 0x500, 0x508, 0x510]), S_OK);
    assert_eq!((source.read_u32(0x500), source.read_u64(0x508)), (Some(0), Some(0)));
}

#[test]
fn arm64_custom_rendering_params_reads_s0_through_s2_and_x1_through_x3() {
    struct Arm64Mem {
        inner: crate::win32::nt6::testing::Sparse,
        s: [f32; 4],
        out_s0: u64,
    }
    impl GuestMemory for Arm64Mem {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.inner.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.inner.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.inner.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 { 8 }
        fn is_arm64(&self) -> bool { true }
        fn xmm(&mut self, index: usize) -> u64 {
            self.s.get(index).copied().unwrap_or(0.0).to_bits() as u64
        }
        fn set_xmm0(&mut self, bits: u64) {
            self.out_s0 = bits;
        }
    }

    let (ctx, inner) = crate::win32::nt6::testing::x64();
    let mut m = Arm64Mem { inner, s: [2.2, 0.75, 0.5, 0.0], out_s0: 0 };
    assert_eq!(super::call(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x100]).unwrap().wide, Some(S_OK));
    let factory = m.read_u64(0x100).unwrap();
    // (this=X0, gamma=S0, contrast=S1, cleartype=S2, geometry=X1(2), mode=X2(4), &params=X3(0x200))
    assert_eq!(
        super::call(&ctx, &mut m, "DW_Factory_CreateCustomRenderingParams", &[factory, 2, 4, 0x200]).unwrap().wide,
        Some(S_OK)
    );
    let params = m.read_u64(0x200).unwrap();
    super::call(&ctx, &mut m, "DW_Params_GetGamma", &[params]).unwrap();
    assert_eq!(f32::from_bits(m.out_s0 as u32), 2.2);
    super::call(&ctx, &mut m, "DW_Params_GetClearTypeLevel", &[params]).unwrap();
    assert_eq!(f32::from_bits(m.out_s0 as u32), 0.5);
    assert_eq!(super::call(&ctx, &mut m, "DW_Params_GetPixelGeometry", &[params]).unwrap().wide, Some(2));
    assert_eq!(super::call(&ctx, &mut m, "DW_Params_GetRenderingMode", &[params]).unwrap().wide, Some(4));
}

#[test]
fn directwrite_calls_reach_it_through_the_dll_registry() {
    // DirectWrite registers with the core (#401): a 32-bit program's
    // call runs the 64-bit code, a 64-bit one's goes with the other
    // leaves, its FLOAT getters have their own 32-bit code and its COM
    // methods are entry points of every process image.
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let import = |name: &str| ImportName::ByName(name.into());
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    assert_eq!(call32(&ctx, &mut m, "DWriteCreateFactory", &[0, 0x50, 0x100]), (OK, 3));
    assert_ne!(m.read_u32(0x100), Some(0));
    assert_eq!(ctx.shared.borrow().ext.get::<State>().objects.len(), 1, "the factory, in the leaf's state");
    // Its one export by its ordinal too (#2714), and no other.
    assert_eq!(crate::win32::arg_count("DWrite.dll", &ImportName::Ordinal(1)), Some(3));
    assert_eq!(crate::win32::arg_count("DWrite.dll", &ImportName::Ordinal(2)), None);
    assert!(crate::win32::dlls::registry::native32("DWRITE.DLL", "DW_Params_GetGamma").is_some_and(|native| native.is_some()));
    assert_eq!(crate::win32::dlls::registry::native32("DWrite.dll", "DW_Params_GetPixelGeometry").map(|native| native.is_some()), Some(false));
    assert!(crate::win32::dlls::registry::native32("gdi32.dll", "DW_Params_GetGamma").is_none());

    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    assert_eq!(crate::win32::x64::arg_count(&ctx, "DWrite.dll", &import("DWriteCreateFactory")), Some(3));
    let outcome = SystemCalls::call(&ctx, &mut m, "DWrite.dll", &import("DWriteCreateFactory"), &Args::from_wide(&[0, 0x50, 0x100], true), 0);
    assert_eq!(outcome.map(|outcome| outcome.value), Some(OK));
    assert_ne!(m.read_u64(0x100), Some(0));
    let entries = crate::win32::entry_points();
    assert!(entries.contains(&("DWrite.dll".to_owned(), "DW_Factory_GetSystemFontCollection".to_owned())));
}
#[test]
fn an_aliased_stem_thinner_than_a_pixel_keeps_one_row_or_column() {
    // A bar 0.94 pixel high split evenly between two rows: the first
    // row is on, the second off; a column split so: the left one.
    let bar = [0, 0, 0, 120, 120, 120, 120, 120, 120, 0, 0, 0];
    assert_eq!(aliased_coverage(&bar, 3), [0, 0, 0, 255, 255, 255, 0, 0, 0, 0, 0, 0]);
    let stem = [[0, 120, 120, 0]; 4].concat();
    assert_eq!(aliased_coverage(&stem, 4), [[0, 255, 0, 0]; 4].concat());
    // Half covered or more is on, as before; an edge of a thick stem
    // under half stays off, and a faint pixel is never turned on.
    let thick = [100, 255, 255, 100, 40, 40, 200, 30];
    assert_eq!(aliased_coverage(&thick, 4), [0, 255, 255, 0, 0, 0, 255, 0]);
}

#[test]
fn segoe_uis_t_keeps_its_crossbar_when_aliased_at_any_baseline() {
    // Firefox's tab title in the system's message font (Segoe UI 9,
    // an em of 12 pixels, #493), drawn aliased: Selawik's "T" has its
    // crossbar, as wide as the letter, wherever the baseline falls.
    let db = committed_fonts();
    let face = db.faces.iter().position(|f| f.family == "Selawik" && f.weight == 400 && f.style == 0).expect("Selawik");
    let data = db.face_data(face);
    let glyph = data.glyph_index(u32::from('T'));
    let scale = 12.0 / data.units_per_em as f32;
    for tenth in 0..10 {
        let rendered = fonts::render(&data, &[(glyph, 2.0, 12.0 + tenth as f32 / 10.0)], [scale, 0.0, 0.0, scale]);
        let width = (rendered.right - rendered.left) as usize;
        let on = aliased_coverage(&rendered.coverage, width);
        let widest = on.chunks(width).map(|row| row.iter().filter(|&&v| v == 255).count()).max().unwrap_or(0);
        // The letter's columns: those a quarter covered somewhere (the
        // bar's ends may cover part of a pixel's width).
        let ink = (0..width).filter(|&x| rendered.coverage.chunks(width).any(|row| row[x] >= 64)).count();
        let rows: Vec<String> = rendered.coverage.chunks(width).map(|row| row.iter().map(|v| format!("{v:4}")).collect()).collect();
        assert!(ink >= 5 && widest + 1 >= ink, "baseline +0.{tenth}: the widest row has {widest} of the {ink} columns on:\n{}", rows.join("\n"));
    }
}
