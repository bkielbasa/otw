//! Tests of custom font collections (#249): a program's loaders, enumerators and streams.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::unicode;

// ── Custom font collections (#249) ──

/// A program's own DirectWrite loaders, as Firefox's are: a font
/// collection loader whose enumerator gives font files, the files
/// (IDWriteFontFile objects of the program's, or OTW's own), and a
/// font file loader whose streams hand out the fonts' bytes. Its COM
/// objects live in `memory`; their methods are "at" addresses that
/// `call_guest_at` recognises, with every call noted.
pub(super) struct Program {
    memory: Sparse,
    /// The fonts' bytes, by the program's key (one byte).
    fonts: Vec<Vec<u8>>,
    /// What the enumerator gives, in order: a program file (by key)
    /// or an object of OTW's.
    files: Vec<Given>,
    position: usize,
    /// Each call: the method and its arguments after `this`.
    calls: Vec<(&'static str, Vec<u64>)>,
    /// References taken (AddRef) and given back (Release), by object.
    refs: HashMap<u64, i32>,
    /// A method made to fail, with its HRESULT.
    fail: Option<(&'static str, u32)>,
}

#[derive(Clone, Copy)]
pub(super) enum Given {
    Key(u8),
    Ours(u64),
}

/// Where the program's objects are: each is its vtable's address, a
/// key byte after it; methods are at METHODS + kind * 0x100 + slot.
pub(super) const COLLECTION_LOADER: u32 = 0x1_0000;
const ENUMERATOR: u32 = 0x1_1000;
const FILE_LOADER: u32 = 0x1_2000;
const STREAM: u32 = 0x1_3000;
/// The program's font files: FILES + key * 0x100.
const FILES: u32 = 0x1_4000;
const VTABLES: u32 = 0x2_0000;
const METHODS: u64 = 0x7000_0000;
/// Where a stream's fragments are, and where keys are kept.
const FRAGMENTS: u32 = 0x4000_0000;
const KEYS: u32 = 0x3_0000;

const KINDS_OF_PROGRAM: [(&str, u32, &[&str]); 5] = [
    ("collection loader", COLLECTION_LOADER, &["CreateEnumeratorFromKey"]),
    ("enumerator", ENUMERATOR, &["MoveNext", "GetCurrentFontFile"]),
    ("file loader", FILE_LOADER, &["CreateStreamFromKey"]),
    ("stream", STREAM, &["ReadFileFragment", "ReleaseFileFragment", "GetFileSize", "GetLastWriteTime"]),
    ("file", FILES, &["GetReferenceKey", "GetLoader", "Analyze"]),
];

impl Program {
    pub(super) fn new(ptr_size: u32, fonts: Vec<Vec<u8>>, files: Vec<Given>) -> Self {
        let mut program = Program { memory: Sparse::new(ptr_size), fonts, files, position: 0, calls: Vec::new(), refs: HashMap::new(), fail: None };
        for (kind, (_, at, _)) in KINDS_OF_PROGRAM.iter().enumerate() {
            let table = VTABLES + kind as u32 * 0x100;
            for slot in 0..8u32 {
                let _ = program.memory.write_ptr(table + slot * ptr_size, METHODS + kind as u64 * 0x100 + u64::from(slot));
            }
            let count = if *at == FILES { 4 } else { 1 };
            for key in 0..count {
                let _ = program.memory.write_ptr(at + key * 0x100, u64::from(table));
                let _ = program.memory.write_bytes(KEYS + key, &[key as u8]);
            }
        }
        program
    }

    fn called(&self, method: &str) -> Vec<Vec<u64>> {
        self.calls.iter().filter(|c| c.0 == method).map(|c| c.1.clone()).collect()
    }

    /// The references the program's object holds beyond its own.
    fn held(&self, object: u32) -> i32 {
        self.refs.get(&u64::from(object)).copied().unwrap_or(0)
    }
}

impl GuestMemory for Program {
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
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let (kind, slot) = (((func - METHODS) >> 8) as usize, (func & 0xFF) as usize);
        let this = args[0];
        if slot == 1 || slot == 2 {
            *self.refs.entry(this).or_default() += if slot == 1 { 1 } else { -1 };
            return Some(1);
        }
        let method = KINDS_OF_PROGRAM[kind].2[slot - 3];
        let rest = args[1..].to_vec();
        self.calls.push((method, rest.clone()));
        if let Some((failing, hr)) = self.fail {
            if failing == method {
                return Some(u64::from(hr));
            }
        }
        let wide = self.memory.ptr_size() == 8;
        let at = |i: usize| rest[i] as u32;
        match method {
            "CreateEnumeratorFromKey" => {
                // (factory, key, size, &enumerator)
                self.position = 0;
                let _ = self.memory.write_ptr(at(3), u64::from(ENUMERATOR));
            }
            "MoveNext" => {
                self.position += 1;
                let _ = self.memory.write_u32(at(0), u32::from(self.position <= self.files.len()));
            }
            "GetCurrentFontFile" => {
                let file = match self.files[self.position - 1] {
                    Given::Key(key) => u64::from(FILES + u32::from(key) * 0x100),
                    Given::Ours(object) => object,
                };
                let _ = self.memory.write_ptr(at(0), file);
            }
            "GetReferenceKey" => {
                // (&key, &size): the file's one-byte key.
                let key = (this as u32 - FILES) / 0x100;
                let _ = self.memory.write_ptr(at(0), u64::from(KEYS + key));
                let _ = self.memory.write_u32(at(1), 1);
            }
            "GetLoader" => {
                *self.refs.entry(u64::from(FILE_LOADER)).or_default() += 1;
                let _ = self.memory.write_ptr(at(0), u64::from(FILE_LOADER));
            }
            "CreateStreamFromKey" => {
                // (key, size, &stream): the key's font behind the stream.
                let key = self.memory.read_bytes(at(0), 1).unwrap()[0];
                let _ = self.memory.write_u32(STREAM + 0x80, u32::from(key));
                let _ = self.memory.write_ptr(at(2), u64::from(STREAM));
            }
            "GetFileSize" => {
                let key = self.memory.read_u32(STREAM + 0x80).unwrap() as usize;
                let _ = self.memory.write_bytes(at(0), &(self.fonts[key].len() as u64).to_le_bytes());
            }
            "ReadFileFragment" => {
                // (&start, offset, size, &context): 64-bit numbers in
                // two slots each for 32-bit code.
                let (offset, size, context) = if wide { (rest[1], rest[2], at(3)) } else { (rest[1] | rest[2] << 32, rest[3] | rest[4] << 32, at(5)) };
                let key = self.memory.read_u32(STREAM + 0x80).unwrap() as usize;
                let bytes = self.fonts[key][offset as usize..(offset + size) as usize].to_vec();
                let _ = self.memory.write_bytes(FRAGMENTS, &bytes);
                let _ = self.memory.write_ptr(at(0), u64::from(FRAGMENTS));
                let _ = self.memory.write_ptr(context, 0xC0);
            }
            _ => {}
        }
        Some(0)
    }
}

pub(super) fn committed_font(name: &str) -> Vec<u8> {
    std::fs::read(std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("fonts").join(name)).unwrap()
}

/// Caladea Regular and Bold (one family) and Gelasio Regular: keys 0, 1, 2.
fn three_fonts() -> Vec<Vec<u8>> {
    ["Caladea-Regular.ttf", "Caladea-Bold.ttf", "Gelasio-Regular.ttf"].iter().map(|n| committed_font(n)).collect()
}

pub(super) fn dw(ctx: &ApiContext, memory: &mut Program, name: &str, args: &[u64]) -> u64 {
    super::call(ctx, memory, name, args).and_then(|o| o.wide).unwrap_or_else(|| panic!("{name} not handled"))
}

/// The factory, with the program's collection and file loaders registered.
pub(super) fn factory_with_loaders(ctx: &ApiContext, m: &mut Program) -> u64 {
    assert_eq!(dw(ctx, m, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
    let factory = m.read_ptr(0x100).unwrap();
    assert_eq!(dw(ctx, m, "DW_Factory_RegisterFontCollectionLoader", &[factory, u64::from(COLLECTION_LOADER)]), S_OK);
    assert_eq!(dw(ctx, m, "DW_Factory_RegisterFontFileLoader", &[factory, u64::from(FILE_LOADER)]), S_OK);
    factory
}

/// A family's name in a collection, and how many fonts it has.
fn family(ctx: &ApiContext, m: &mut Program, collection: u64, index: u64) -> (String, u64) {
    assert_eq!(dw(ctx, m, "DW_Collection_GetFontFamily", &[collection, index, 0x200]), S_OK);
    let family = m.read_ptr(0x200).unwrap();
    assert_eq!(dw(ctx, m, "DW_Family_GetFamilyNames", &[family, 0x208]), S_OK);
    let names = m.read_ptr(0x208).unwrap();
    assert_eq!(dw(ctx, m, "DW_Strings_GetString", &[names, 0, 0x400, 64]), S_OK);
    let name = String::from_utf16_lossy(&unicode::read_wstr(m, 0x400));
    (name, dw(ctx, m, "DW_Family_GetFontCount", &[family]))
}

#[test]
fn a_custom_collection_holds_the_fonts_the_programs_enumerator_gives() {
    // Firefox's GPU process builds collections of its own fonts this
    // way; OTW answered E_NOTIMPL. The enumerator gives Caladea
    // Regular and Bold and Gelasio, and Caladea Regular again.
    let (ctx, _) = crate::win32::nt6::testing::x64();
    let fonts = three_fonts();
    let mut m = Program::new(8, fonts.clone(), vec![Given::Key(0), Given::Key(1), Given::Key(2), Given::Key(0)]);
    let factory = factory_with_loaders(&ctx, &mut m);
    let _ = m.write_bytes(0x180, b"bundled");
    let args = [factory, u64::from(COLLECTION_LOADER), 0x180, 7, 0x108];
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), S_OK);
    let collection = m.read_ptr(0x108).unwrap();
    assert_ne!(collection, 0);
    // The loader was asked for an enumerator with the factory and the key.
    assert_eq!(m.called("CreateEnumeratorFromKey"), [vec![factory, 0x180, 7, m.called("CreateEnumeratorFromKey")[0][3]]]);
    // Each file read once through a stream of the program's file
    // loader: its whole size, from 0, fragment and stream given back.
    assert_eq!(m.called("CreateStreamFromKey").len(), 3, "the repeated file is read once");
    for (call, font) in m.called("ReadFileFragment").iter().zip(&fonts) {
        assert_eq!((call[1], call[2]), (0, font.len() as u64));
    }
    assert_eq!(m.called("ReleaseFileFragment"), vec![vec![0xC0]; 3]);
    assert_eq!(m.held(STREAM), -3, "each stream released");
    assert_eq!(m.held(ENUMERATOR), -1, "the enumerator released");
    for key in 0..3 {
        assert_eq!(m.held(FILES + key * 0x100), -(1 + i32::from(key == 0)), "each file given released");
    }
    // Two families: Caladea's two fonts, Gelasio's one.
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]), 2);
    assert_eq!(family(&ctx, &mut m, collection, 0), ("Caladea".to_string(), 2));
    assert_eq!(family(&ctx, &mut m, collection, 1), ("Gelasio".to_string(), 1));
    let caladea: Vec<u8> = "Caladea\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes(0x500, &caladea);
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_FindFamilyName", &[collection, 0x500, 0x210, 0x214]), S_OK);
    assert_eq!((m.read_u32(0x210), m.read_u32(0x214)), (Some(0), Some(1)));
    // The system collection is not it.
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_GetSystemFontCollection", &[factory, 0x110, 0]), S_OK);
    assert_ne!(m.read_ptr(0x110), Some(collection));
    // Caladea's bold font: its face reads the bold file's tables.
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamily", &[collection, 0, 0x218]), S_OK);
    let family = m.read_ptr(0x218).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Family_GetFirstMatchingFont", &[family, 700, 5, 0, 0x220]), S_OK);
    let font = m.read_ptr(0x220).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Font_GetWeight", &[font]), 700);
    assert_eq!(dw(&ctx, &mut m, "DW_Font_GetFontFamily", &[font, 0x228]), S_OK);
    let of_font = m.read_ptr(0x228).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Family_GetFontCollection", &[of_font, 0x230]), S_OK);
    assert_eq!(m.read_ptr(0x230), Some(collection), "a font's family is of its own collection");
    assert_eq!(dw(&ctx, &mut m, "DW_Font_CreateFontFace", &[font, 0x238]), S_OK);
    let face = m.read_ptr(0x238).unwrap();
    let head = u32::from_le_bytes(*b"head") as u64;
    assert_eq!(dw(&ctx, &mut m, "DW_Face_TryGetFontTable", &[face, head, 0x240, 0x248, 0x250, 0x258]), S_OK);
    let (at, size) = (m.read_ptr(0x240).unwrap() as u32, m.read_u32(0x248).unwrap());
    let bold = fonts::FaceData::parse(std::sync::Arc::new(fonts[1].clone()), 0);
    assert_eq!(m.read_bytes(at, size as usize).unwrap(), bold.table(b"head").unwrap());
    assert_eq!(dw(&ctx, &mut m, "DW_Face_GetType", &[face]), 1);
    // The face's file is the program's: its key and loader.
    assert_eq!(dw(&ctx, &mut m, "DW_Face_GetFiles", &[face, 0x260, 0x268]), S_OK);
    let file = m.read_ptr(0x268).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_File_GetReferenceKey", &[file, 0x270, 0x278]), S_OK);
    assert_eq!(m.read_u32(0x278), Some(1));
    let key = m.read_ptr(0x270).unwrap() as u32;
    assert_eq!(m.read_bytes(key, 1), Some(vec![1]));
    let before = m.held(FILE_LOADER);
    assert_eq!(dw(&ctx, &mut m, "DW_File_GetLoader", &[file, 0x280]), S_OK);
    assert_eq!(m.read_ptr(0x280), Some(u64::from(FILE_LOADER)));
    assert_eq!(m.held(FILE_LOADER), before + 1, "a reference for the caller");
    assert_eq!(dw(&ctx, &mut m, "DW_File_Analyze", &[file, 0x290, 0x294, 0x298, 0x29C]), S_OK);
    assert_eq!((m.read_u32(0x290), m.read_u32(0x294), m.read_u32(0x29C)), (Some(1), Some(2), Some(1)));
    // A face of another collection is not this one's font.
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFromFontFace", &[collection, face, 0x2A0]), S_OK);
    let system = m.read_ptr(0x110).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFromFontFace", &[system, face, 0x2A0]), DWRITE_E_NOFONT);
    assert_eq!(m.read_ptr(0x2A0), Some(0));
    // The GDI interop names its family.
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_GetGdiInterop", &[factory, 0x2A8]), S_OK);
    let interop = m.read_ptr(0x2A8).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Interop_ConvertFontToLOGFONT", &[interop, font, 0x600, 0x2B0]), S_OK);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut m, 0x600 + 28)), "Caladea");
}

#[test]
fn a_32_bit_programs_loaders_are_called_with_4_byte_pointers_and_split_64_bit_numbers() {
    // 32-bit Firefox's GPU process: stdcall, `this` and each argument
    // a slot, ReadFileFragment's offset and size two slots each.
    let (ctx, _) = crate::win32::nt6::testing::x86();
    let fonts = three_fonts();
    let mut m = Program::new(4, fonts.clone(), vec![Given::Key(2)]);
    let factory = factory_with_loaders(&ctx, &mut m);
    for (name, slots) in [("DW_Factory_CreateCustomFontCollection", 5), ("DW_Factory_CreateCustomFontFileReference", 5), ("DW_Factory_RegisterFontCollectionLoader", 2)] {
        assert_eq!(arg_count32(name), Some(slots), "{name}");
    }
    let _ = m.write_bytes(0x100, &[0xEE; 16]);
    let args = [factory, u64::from(COLLECTION_LOADER), 0x180, 1, 0x100];
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), S_OK);
    assert_eq!(m.read_u32(0x104), Some(0xEEEE_EEEE), "a 4-byte collection pointer");
    let size = fonts[2].len() as u64;
    let read = m.called("ReadFileFragment");
    assert_eq!(read.len(), 1);
    assert_eq!(&read[0][1..5], [0, 0, size, 0], "offset low, high; size low, high");
    assert_eq!(m.called("GetReferenceKey").len(), 1);
    let collection = u64::from(m.read_u32(0x100).unwrap());
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]), 1);
}

#[test]
fn a_collection_of_otws_own_files_reads_no_stream_of_the_programs() {
    // Firefox's enumerators make the files themselves: with
    // CreateCustomFontFileReference on its file loader, or
    // CreateFontFileReference of a fonts-folder file.
    let (ctx, _) = crate::win32::nt6::testing::x64();
    let db = fonts::db();
    let system = db.files.iter().position(|f| f.embedded.is_some()).expect("the caption font");
    let mut m = Program::new(8, three_fonts(), Vec::new());
    let factory = factory_with_loaders(&ctx, &mut m);
    // A file of the program's loader, read now.
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontFileReference", &[factory, u64::from(KEYS + 2), 1, u64::from(FILE_LOADER), 0x120]), S_OK);
    let custom = m.read_ptr(0x120).unwrap();
    assert_eq!(m.called("ReadFileFragment").len(), 1);
    // A file of the fonts folder.
    let path: Vec<u8> = format!("C:\\WINDOWS\\FONTS\\{}\0", db.files[system].guest_name).encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes(0x700, &path);
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, 0x700, 0, 0x128]), S_OK);
    let local = m.read_ptr(0x128).unwrap();
    m.files = vec![Given::Ours(custom), Given::Ours(local)];
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &[factory, u64::from(COLLECTION_LOADER), 0, 0, 0x130]), S_OK);
    assert_eq!(m.called("ReadFileFragment").len(), 1, "nothing read again");
    let collection = m.read_ptr(0x130).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]), 2);
    let names: Vec<String> = (0..2).map(|i| family(&ctx, &mut m, collection, i).0).collect();
    assert!(names.contains(&"Gelasio".to_string()), "{names:?}");
    assert!(names.contains(&db.faces[db.faces.iter().position(|f| f.file == system).unwrap()].family), "{names:?}");
    // The custom file's face: CreateFontFace of it.
    let _ = m.write_ptr(0x138, custom);
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFace", &[factory, 1, 1, 0x138, 0, 0, 0x140]), S_OK);
    let face = m.read_ptr(0x140).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Face_GetGlyphCount", &[face]) as usize, fonts::FaceData::parse(std::sync::Arc::new(three_fonts()[2].clone()), 0).glyph_count());
    // Its key and loader are the program's.
    assert_eq!(dw(&ctx, &mut m, "DW_File_GetLoader", &[custom, 0x148]), S_OK);
    assert_eq!(m.read_ptr(0x148), Some(u64::from(FILE_LOADER)));
    // A file through OTW's local loader keys its set too: its stream
    // reads that file.
    assert_eq!(dw(&ctx, &mut m, "DW_File_GetReferenceKey", &[local, 0x150, 0x158]), S_OK);
    assert_eq!(dw(&ctx, &mut m, "DW_File_GetLoader", &[local, 0x160]), S_OK);
    let (key, size, loader) = (m.read_ptr(0x150).unwrap(), m.read_u32(0x158).unwrap(), m.read_ptr(0x160).unwrap());
    assert_eq!(dw(&ctx, &mut m, "DW_Loader_CreateStreamFromKey", &[loader, key, u64::from(size), 0x168]), S_OK);
    let stream = m.read_ptr(0x168).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Stream_GetFileSize", &[stream, 0x170]), S_OK);
    assert_eq!(m.read_u64(0x170), Some(db.files[system].size));
}

#[test]
fn loaders_are_registered_once_and_a_collection_needs_its_loader_registered() {
    let (ctx, _) = crate::win32::nt6::testing::x64();
    let mut m = Program::new(8, three_fonts(), vec![Given::Key(0)]);
    assert_eq!(dw(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
    let factory = m.read_ptr(0x100).unwrap();
    let loader = u64::from(COLLECTION_LOADER);
    // Not registered: E_INVALIDARG, and no collection.
    let _ = m.write_ptr(0x108, 0xDEAD);
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &[factory, loader, 0, 0, 0x108]), E_INVALIDARG);
    assert_eq!(m.read_ptr(0x108), Some(0));
    assert!(m.calls.is_empty());
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontFileReference", &[factory, u64::from(KEYS), 1, u64::from(FILE_LOADER), 0x108]), E_INVALIDARG);
    // Registered once, with a reference; twice is an error.
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_RegisterFontCollectionLoader", &[factory, loader]), S_OK);
    assert_eq!(m.held(COLLECTION_LOADER), 1);
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_RegisterFontCollectionLoader", &[factory, loader]), DWRITE_E_ALREADYREGISTERED);
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_RegisterFontCollectionLoader", &[factory, 0]), E_INVALIDARG);
    // A collection loader is not a file loader.
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_UnregisterFontFileLoader", &[factory, loader]), E_INVALIDARG);
    // Unregistered: the reference given back, and no collection again.
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_UnregisterFontCollectionLoader", &[factory, loader]), S_OK);
    assert_eq!(m.held(COLLECTION_LOADER), 0);
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_UnregisterFontCollectionLoader", &[factory, loader]), E_INVALIDARG);
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &[factory, loader, 0, 0, 0x108]), E_INVALIDARG);
    // OTW's local loader is registered already.
    let _ = m.write_bytes(0x700, &crate::win32::nt6::testing::wide("C:\\NO\\SUCH.TTF"));
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, 0x700, 0, 0x110]), DWRITE_E_FILENOTFOUND);
    let local = {
        let db = fonts::db();
        let path = format!("C:\\WINDOWS\\FONTS\\{}", db.files[0].guest_name);
        let _ = m.write_bytes(0x700, &crate::win32::nt6::testing::wide(&path));
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, 0x700, 0, 0x110]), S_OK);
        let file = m.read_ptr(0x110).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_File_GetLoader", &[file, 0x118]), S_OK);
        m.read_ptr(0x118).unwrap()
    };
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_RegisterFontFileLoader", &[factory, local]), DWRITE_E_ALREADYREGISTERED);
}

#[test]
fn a_failing_enumerator_or_loader_fails_the_collection_with_its_error() {
    let (ctx, _) = crate::win32::nt6::testing::x64();
    let mut m = Program::new(8, three_fonts(), vec![Given::Key(0), Given::Key(1)]);
    let factory = factory_with_loaders(&ctx, &mut m);
    let args = [factory, u64::from(COLLECTION_LOADER), 0, 0, 0x108];
    m.fail = Some(("CreateEnumeratorFromKey", 0x8007_000E));
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), 0x8007_000E);
    assert_eq!(m.read_ptr(0x108), Some(0));
    m.fail = Some(("GetCurrentFontFile", 0x8000_4005));
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), E_FAIL);
    assert_eq!(m.held(ENUMERATOR), -1, "the enumerator released all the same");
    // A file its stream cannot read is left out.
    m.fail = Some(("ReadFileFragment", 0x8000_4005));
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), S_OK);
    let collection = m.read_ptr(0x108).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]), 0);
    assert_eq!(m.held(STREAM), -2, "each stream released");
    // An empty enumeration: an empty collection.
    m.fail = None;
    m.files.clear();
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), S_OK);
    let empty = m.read_ptr(0x108).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[empty]), 0);
}

#[test]
fn a_bundled_font_is_read_from_its_path_once_and_found_again_through_its_key() {
    // What Firefox does with its bundled Twemoji Mozilla (seen in a
    // 64-bit run, nine times in a minute): its collection loader's
    // enumerator calls CreateFontFileReference with the file's path
    // in the program folder, from inside CreateCustomFontCollection;
    // later it asks the face's file for its key and the local loader
    // for the path of that key.
    let drive = crate::win32::crt::TestDir::drive("dwrite-bundled");
    std::fs::create_dir_all(drive.join("Program Files/App/fonts")).unwrap();
    let font = three_fonts().swap_remove(2);
    std::fs::write(drive.join("Program Files/App/fonts/Bundled.ttf"), &font).unwrap();
    let (ctx, _) = crate::win32::nt6::testing::x64();
    let mut m = Program::new(8, Vec::new(), Vec::new());
    let factory = factory_with_loaders(&ctx, &mut m);
    let path = "C:\\Program Files\\App\\fonts\\Bundled.ttf";
    let _ = m.write_bytes(0x700, &crate::win32::nt6::testing::wide(path));
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, 0x700, 0, 0x120]), S_OK);
    let file = m.read_ptr(0x120).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, 0x700, 0, 0x128]), S_OK);
    let again = m.read_ptr(0x128).unwrap();
    let sets = ctx.shared.borrow().ext.get::<State>().sets.len();
    assert_eq!(sets, 1, "read once");
    m.files = vec![Given::Ours(file)];
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &[factory, u64::from(COLLECTION_LOADER), 0, 0, 0x130]), S_OK);
    let collection = m.read_ptr(0x130).unwrap();
    assert_eq!(family(&ctx, &mut m, collection, 0), ("Gelasio".to_string(), 1));
    // The file's key, through OTW's local loader: its path.
    assert_eq!(dw(&ctx, &mut m, "DW_File_GetReferenceKey", &[again, 0x140, 0x148]), S_OK);
    assert_eq!(dw(&ctx, &mut m, "DW_File_GetLoader", &[again, 0x150]), S_OK);
    let (key, size, loader) = (m.read_ptr(0x140).unwrap(), m.read_u32(0x148).unwrap(), m.read_ptr(0x150).unwrap());
    assert_eq!(dw(&ctx, &mut m, "DW_Loader_GetFilePathLengthFromKey", &[loader, key, u64::from(size), 0x158]), S_OK);
    assert_eq!(m.read_u32(0x158), Some(path.len() as u32));
    assert_eq!(dw(&ctx, &mut m, "DW_Loader_GetFilePathFromKey", &[loader, key, u64::from(size), 0x800, 260]), S_OK);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut m, 0x800)), path);
    // Analyze: a supported TrueType file of one face; its face.
    assert_eq!(dw(&ctx, &mut m, "DW_File_Analyze", &[again, 0x160, 0x164, 0x168, 0x16C]), S_OK);
    assert_eq!((m.read_u32(0x160), m.read_u32(0x16C)), (Some(1), Some(1)));
    let _ = m.write_ptr(0x170, again);
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFace", &[factory, 1, 1, 0x170, 0, 0, 0x178]), S_OK);
    assert_ne!(m.read_ptr(0x178), Some(0));
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFace", &[factory, 1, 1, 0x170, 1, 0, 0x178]), DWRITE_E_FILEFORMAT, "no second face");
    assert_eq!(m.read_ptr(0x178), Some(0));
}

#[test]
fn a_bundled_font_is_read_once_for_every_process_while_it_stays_as_it_is() {
    // Each of Firefox's six processes read its Twemoji Mozilla again
    // (#1993): 8.8 MB at a start for a 1.5 MB file.
    let dir = crate::win32::crt::TestDir::new("dwrite-program-font");
    let path = dir.join("Bundled.ttf");
    let font = three_fonts().swap_remove(2);
    std::fs::write(&path, &font).unwrap();
    let first = program_font(&path).expect("read");
    assert_eq!(*first, font);
    let again = program_font(&path).expect("read");
    assert!(std::sync::Arc::ptr_eq(&first, &again), "read again");
    // Another file there (another size): read again.
    let other = three_fonts().swap_remove(0);
    assert_ne!(other.len(), font.len());
    std::fs::write(&path, &other).unwrap();
    assert_eq!(*program_font(&path).expect("read"), other);
    std::fs::remove_file(&path).unwrap();
    assert!(program_font(&path).is_none());
}

#[test]
fn a_font_database_of_bytes_groups_its_faces_by_family_without_aliases() {
    let fonts = three_fonts();
    let db = FontDb::from_bytes(vec![
        ("A.TTF".into(), std::sync::Arc::new(fonts[2].clone())),
        ("B.TTF".into(), std::sync::Arc::new(fonts[0].clone())),
        ("C.TTF".into(), std::sync::Arc::new(fonts[1].clone())),
        ("JUNK".into(), std::sync::Arc::new(vec![0; 64])),
    ]);
    assert_eq!(db.files.len(), 4, "a file with no faces stays");
    assert_eq!(db.faces.len(), 3);
    let families: Vec<(&str, usize)> = db.families.iter().map(|f| (f.name.as_str(), f.faces.len())).collect();
    assert_eq!(families, [("Caladea", 2), ("Gelasio", 1)]);
    assert_eq!(db.file_data(1).len(), fonts[0].len(), "read from the bytes given");
    assert_eq!(db.face_data(0).table(b"head").map(<[u8]>::len), Some(54));
}
