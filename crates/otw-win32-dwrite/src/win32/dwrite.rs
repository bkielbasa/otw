//! DirectWrite (`DWrite.dll`): the font and glyph rendering API current
//! Windows programs draw text with, over the host's TrueType fonts
//! (`win32::fonts`). Served: the factory, the system font collection with
//! its families, fonts and localized names, font faces (metrics, glyph
//! lookup, font tables), font files with the local loader and streams,
//! rendering parameters, glyph-run analyses that draw glyphs into alpha
//! textures, glyph outlines, and GDI interop for LOGFONTs. Of the
//! interfaces added after Windows 7, IDWriteFactory2's glyph-run analysis,
//! its colour glyph runs (COLR layers coloured from CPAL palettes,
//! `colr`), and its system font fallback (IDWriteFontFallback: the fonts
//! a character the asked-for family lacks comes from, as GDI links them,
//! `fontlink`); font faces up to IDWriteFontFace5, with their font
//! resources and face references; the text analyzer (IDWriteTextAnalyzer
//! and IDWriteTextAnalyzer1: scripts, bidi levels, line breakpoints,
//! simple shaping and placements, `analyzer`) and number substitutions;
//! text formats and text layouts of simple left-to-right text up to
//! IDWriteTextLayout4, drawn through the program's renderer (`text`,
//! `layout`, `draw`, #1948); GDI interop's bitmap render targets, glyph
//! runs drawn into a memory DC's DIB (`target`, #1980).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

pub(crate) mod analyzer;
pub mod bidi;
mod brackets;
mod interfaces;
mod abi;
mod objects;
mod metrics;
mod runs;
mod loader;
mod text;
mod layout;
mod draw;
mod target;
pub mod d2d;
#[cfg(test)]
mod cff_tests;
#[cfg(test)]
mod core_tests;
#[cfg(test)]
mod wide32_tests;
#[cfg(test)]
mod loader_tests;
#[cfg(test)]
mod names_tests;
#[cfg(test)]
mod face_tests;
#[cfg(test)]
mod colour_tests;
#[cfg(test)]
mod variable_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod analysis3_tests;
#[cfg(test)]
mod factory6_tests;
#[cfg(test)]
mod source_sans_tests;

use crate::win32::{
    colr,
    fonts::{self, FontDb},
    ttfont::{outline_figures, Figure, Segment},
    ApiContext, ApiOutcome, GuestMemory,
};
pub use self::{interfaces::*, abi::*};
pub(crate) use self::runs::*;
use self::{objects::*, metrics::*, loader::*};
use crate::win32::nt6::typeinfo::{read_ptr, wide_at, write_ptr};

const S_OK: u64 = 0;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;

/// DirectWrite in the DLL registry (#401): a 32-bit program's calls run
/// the 64-bit code, each method popping its own stack slots (#207).
pub struct DirectWrite;

/// What `leaves` registers.
pub static DLL: DirectWrite = DirectWrite;

fn is_dwrite(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("dwrite.dll")
}

impl crate::win32::dlls::Dll for DirectWrite {
    fn name(&self) -> &'static str {
        "dwrite"
    }

    fn order(&self) -> u8 {
        10
    }

    fn wide32_arg_count(&self, dll: &str, name: &crate::kernel::pe::ImportName) -> crate::win32::dlls::Answer<usize> {
        is_dwrite(dll).then(|| name.as_str().and_then(arg_count32))
    }

    fn wide32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &crate::kernel::pe::ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = name.as_str().filter(|_| is_dwrite(dll))?;
        Some(call(ctx, memory, text, &widen32(text, args)))
    }

    fn arg_count64(&self, dll: &str, name: &crate::kernel::pe::ImportName) -> crate::win32::dlls::Answer<usize> {
        is_dwrite(dll).then(|| name.as_str().and_then(arg_count))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &crate::kernel::pe::ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        is_dwrite(dll).then(|| call(ctx, memory, name.as_str()?, args))
    }

    // Its FLOAT getters' code for 32-bit processes.
    fn native32(&self, dll: &str, name: &str) -> crate::win32::dlls::Answer<crate::kernel::syscall::Native> {
        is_dwrite(dll).then(|| native32(name))
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        entries.extend(entry_names().into_iter().map(|name| ("DWrite.dll".to_owned(), name)));
    }
}
const E_INVALIDARG: u64 = 0x8007_0057;
const E_FAIL: u64 = 0x8000_4005;
const E_NOT_SUFFICIENT_BUFFER: u64 = 0x8007_007A;
const DWRITE_E_FILEFORMAT: u64 = 0x8898_5000;
const DWRITE_E_NOFONT: u64 = 0x8898_5002;
const DWRITE_E_FILENOTFOUND: u64 = 0x8898_5003;
const DWRITE_E_ALREADYREGISTERED: u64 = 0x8898_5006;
const DWRITE_E_NOCOLOR: u64 = 0x8898_500C;
const E_NOT_VALID_STATE: u64 = 0x8007_139F;

#[derive(Clone, Debug)]
enum Object {
    Factory,
    Collection,
    Family(usize),
    FontList(Vec<usize>),
    Font(usize),
    Strings(Vec<(String, String)>),
    Face(usize, u32),
    File(usize),
    Loader,
    Stream(usize),
    Params { gamma: f32, contrast: f32, cleartype: f32, geometry: u32, mode: u32 },
    Analysis { rendered: fonts::Rendered, aliased: bool },
    Interop,
    Fallback,
    /// A face's font resource: the face of its file, whatever its
    /// simulations.
    Resource(usize),
    /// A reference to a face and its simulations.
    Reference(usize, u32),
    /// A glyph run's colour runs (TranslateColorGlyphRun): `count` of
    /// them, `stride` bytes apart from `block` (the runs' arrays after
    /// them), and the one MoveNext came to (None before the first).
    ColorRuns { block: u32, count: u32, stride: u32, current: Option<u32> },
    /// The text analyzer (one per process).
    Analyzer,
    /// A number substitution: its DWRITE_NUMBER_SUBSTITUTION_METHOD.
    NumberSubstitution { method: u32 },
    /// A text format, a text layout, a typography, the ellipsis trimming
    /// sign (#1948): what they hold is `State::items`'.
    TextFormat,
    TextLayout,
    Typography,
    InlineObject,
    /// A bitmap render target (#1980): what it holds is `State::targets`'.
    BitmapTarget,
}

impl Object {
    fn kind(&self) -> Kind {
        match self {
            Object::Factory => Kind::Factory,
            Object::Collection => Kind::Collection,
            Object::Family(_) => Kind::Family,
            Object::FontList(_) => Kind::FontList,
            Object::Font(_) => Kind::Font,
            Object::Strings(_) => Kind::Strings,
            Object::Face(..) => Kind::Face,
            Object::File(_) => Kind::File,
            Object::Loader => Kind::Loader,
            Object::Stream(_) => Kind::Stream,
            Object::Params { .. } => Kind::Params,
            Object::Analysis { .. } => Kind::Analysis,
            Object::Interop => Kind::Interop,
            Object::Fallback => Kind::Fallback,
            Object::Resource(_) => Kind::Resource,
            Object::Reference(..) => Kind::Reference,
            Object::ColorRuns { .. } => Kind::ColorRuns,
            Object::Analyzer => Kind::Analyzer,
            Object::NumberSubstitution { .. } => Kind::NumberSubstitution,
            Object::TextFormat => Kind::TextFormat,
            Object::TextLayout => Kind::TextLayout,
            Object::Typography => Kind::Typography,
            Object::InlineObject => Kind::InlineObject,
            Object::BitmapTarget => Kind::BitmapTarget,
        }
    }
}

/// Where a font file of a set came from.
#[derive(Clone, Debug, PartialEq)]
enum Origin {
    /// A file OTW reads itself (the fonts folder, a path the program named):
    /// OTW's local loader's.
    Local,
    /// The program's own IDWriteFontFileLoader, and the file's key with it.
    Program { loader: u64, key: Vec<u8> },
}

/// A set of fonts other than the system's: a custom font collection's
/// files, or one file the program made a reference to.
struct Set {
    db: std::sync::Arc<FontDb>,
    origins: Vec<Origin>,
}

/// The fonts of a set: the system's (set 0) or one of the process's own.
#[derive(Clone)]
enum Db {
    System,
    Custom(std::sync::Arc<FontDb>),
}

impl std::ops::Deref for Db {
    type Target = FontDb;
    fn deref(&self) -> &FontDb {
        match self {
            Db::System => fonts::db(),
            Db::Custom(db) => db,
        }
    }
}

/// The set of the system's fonts.
const SYSTEM: usize = 0;

#[derive(Default)]
pub struct State {
    /// Each object: what it is, its references, and the set of fonts its
    /// indices (family, face, file) are into.
    objects: HashMap<u32, (Object, u32, usize)>,
    vtables: HashMap<Kind, u32>,
    singletons: HashMap<(Kind, usize), u32>,
    /// What each collection object lists.
    collections: HashMap<u32, Listing>,
    /// Faces by set, face, simulations, axis values (the values' bits;
    /// none for a face at its font's defaults) and the Windows family a
    /// stand-in was taken from (`named`).
    faces: HashMap<(usize, usize, u32, Vec<u32>, Option<usize>), u32>,
    /// The Windows family the font lists, fonts, faces and face references
    /// of a stand-in were taken from ("Segoe UI" for Selawik), by object:
    /// the family they say they are of (#2763).
    named: HashMap<u32, usize>,
    /// The axis values (user units, one per `fvar` axis) of the faces and
    /// face references of a variable font's instance other than its
    /// default one (#374), by object.
    instances: HashMap<u32, Vec<f32>>,
    /// Font files copied into guest memory for streams, by set and file.
    file_views: HashMap<(usize, usize), u32>,
    /// Font tables copied into guest memory (TryGetFontTable), by font
    /// file and the table's place in it: (address, length). Each is copied
    /// once and handed out again on every later call (#110), as Windows
    /// hands out a pointer into the font file; ReleaseFontTable leaves it
    /// there for the next.
    tables: HashMap<(usize, usize, usize, usize), (u32, u32)>,
    /// The process's own sets: set `n` is `sets[n - 1]`.
    sets: Vec<Set>,
    /// The program's loaders registered with the factory.
    collection_loaders: Vec<u64>,
    file_loaders: Vec<u64>,
    /// The sets of font files read from a path (upper case) the program
    /// named, each read once.
    paths: HashMap<String, usize>,
    /// The text formats, layouts, typographies and trimming signs, by
    /// object.
    items: HashMap<u32, text::Item>,
    /// The bitmap render targets, by object.
    targets: HashMap<u32, target::Target>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "dwrite::State({} objects)", self.objects.len())
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    // What the callee removes: nothing for x64 and ARM64 code, the stack
    // slots for 32-bit code (`stdcall`).
    let count = if memory.ptr_size() == 4 { arg_count32(name).unwrap_or(0) } else { 10 };
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    if name == "DWriteCreateFactory" {
        // (type, iid, &factory)
        let factory = singleton(ctx, memory, SYSTEM, Object::Factory);
        put_ptr(memory, arg(2), factory);
        return ok(S_OK);
    }
    let rest = name.strip_prefix("DW_")?;
    let (kind_name, method) = rest.split_once('_')?;
    let this = p(0);
    let Some((object_here, set)) = object_in(ctx, this.into()) else {
        return ok(E_INVALIDARG);
    };
    // The fonts this object's indices are into.
    let fonts_of_set = db_of(ctx, set);
    let db: &FontDb = &fonts_of_set;
    if trace() {
        eprintln!("[dwrite] {kind_name}.{method}");
    }
    let kind = object_here.kind();
    match method {
        "QueryInterface" => {
            let iid = memory.read_bytes_at(arg(1), 16).unwrap_or_default();
            let known = iid == guid_bytes("00000000-0000-0000-c000-000000000046")
                || interfaces(kind).iter().any(|g| iid == guid_bytes(g));
            if known {
                put_ptr(memory, arg(2), this);
                return ok(S_OK);
            }
            if trace() {
                eprintln!("[dwrite] {kind_name}.QueryInterface: no {iid:02x?}");
            }
            put_ptr(memory, arg(2), 0);
            return ok(E_NOINTERFACE);
        }
        "AddRef" | "Release" => {
            let mut shared = ctx.shared.borrow_mut();
            let refs = shared.ext.get_mut::<State>().objects.get_mut(&this).map(|(_, r, _)| {
                if method == "AddRef" {
                    *r += 1;
                } else {
                    *r = r.saturating_sub(1);
                }
                *r
            });
            // A colour run enumerator's runs go with its last reference
            // (a program translates a run for each colour glyph it draws).
            if let (Some(0), Object::ColorRuns { block, .. }) = (refs, &object_here) {
                shared.ext.get_mut::<State>().objects.remove(&this);
                shared.heap.free(*block);
                shared.heap.free(this);
                return ok(0);
            }
            // A text object's memory goes with its last reference too (a
            // program makes a layout for each string it measures).
            if refs == Some(0) && matches!(object_here, Object::TextFormat | Object::TextLayout | Object::Typography | Object::InlineObject) {
                drop(shared);
                text::released(ctx, this);
                return ok(0);
            }
            // A bitmap render target's DC and bitmap go with it (Sublime
            // Text makes one about once a second).
            if refs == Some(0) && matches!(object_here, Object::BitmapTarget) {
                drop(shared);
                target::released(ctx, memory, this);
                return ok(0);
            }
            return ok(refs.unwrap_or(0).max(1) as u64);
        }
        _ => {}
    }
    match (object_here, method) {
        // ── Factory ──
        // IDWriteFactory3's (downloadable, &collection, check for
        // updates) and IDWriteFactory6's (downloadable, family model,
        // &collection, #1882) are the same collection: its families are
        // OTW's, whatever the model asked for.
        (Object::Factory, "GetSystemFontCollection" | "GetSystemFontCollection3" | "GetSystemFontCollection6") => {
            let collection = collection_object(ctx, memory, set);
            let out = match method {
                "GetSystemFontCollection" => arg(1),
                "GetSystemFontCollection3" => arg(2),
                _ => arg(3),
            };
            put_ptr(memory, out, collection);
            ok(S_OK)
        }
        (Object::Factory, "CreateFontFaceReference" | "CreateFontFaceReferenceFromPath") => {
            // (file, index, simulations, &reference) or (path, &write
            // time, index, simulations, &reference): which of the two
            // overloads a slot is, is told by its first argument too.
            let file = object_in(ctx, arg(1)).and_then(|(o, of)| if let Object::File(f) = o { Some((f, of)) } else { None });
            let (index, simulations, out) = if file.is_some() { (p(2), p(3), arg(4)) } else { (p(3), p(4), arg(5)) };
            put_ptr(memory, out, 0);
            let found = match file {
                Some((file, of)) => db_of(ctx, of).faces.iter().position(|f| f.file == file && f.index == index).map(|face| (face, of)),
                None => {
                    let path = wide_at(memory, arg(1));
                    let system = db_of(ctx, SYSTEM);
                    let host = crate::win32::crt::host_path_in(ctx, path.as_bytes());
                    fonts::installed::file_at(&system, &path, host.as_deref()).and_then(|file| system.faces.iter().position(|f| f.file == file && f.index == index)).map(|face| (face, SYSTEM))
                }
            };
            match found {
                Some((face, of)) => {
                    let reference = reference_object(ctx, memory, of, face, simulations, Vec::new());
                    put_ptr(memory, out, reference);
                    ok(S_OK)
                }
                None if file.is_some() => ok(DWRITE_E_FILEFORMAT),
                None => ok(DWRITE_E_FILENOTFOUND),
            }
        }
        // No container (WOFF, WOFF2) is unpacked.
        (Object::Factory, "AnalyzeContainerType") => ok(0),
        // Font sets and their builders, the download queue and in-memory
        // loaders are not served: a program goes on without them (Qt 6
        // makes its application fonts' faces from their files instead).
        (Object::Factory, "GetSystemFontSet" | "CreateFontSetBuilder" | "GetFontDownloadQueue" | "CreateFontSetBuilder5" | "CreateInMemoryFontFileLoader" | "CreateFontSetBuilder6") => {
            put_ptr(memory, arg(1), 0);
            ok(E_NOTIMPL)
        }
        (Object::Factory, "CreateFontFileReference") => {
            // (path, &time, &file): a file of the fonts folder, else the
            // file at the path (a program's own fonts: Firefox's bundled
            // Twemoji Mozilla), read once into a set of its own.
            let path = wide_at(memory, arg(1));
            let host = crate::win32::crt::host_path_in(ctx, path.as_bytes());
            if let Some(file) = fonts::installed::file_at(db, &path, host.as_deref()) {
                let object = new_object(ctx, memory, SYSTEM, Object::File(file));
                put_ptr(memory, arg(3), object);
                return ok(S_OK);
            }
            // Firefox makes its bundled-fonts collection again and again
            // (nine times in a minute): the file is read once.
            let known = ctx.shared.borrow().ext.get::<State>().paths.get(&path.to_uppercase()).copied();
            if let Some(known) = known {
                let object = new_object(ctx, memory, known, Object::File(0));
                put_ptr(memory, arg(3), object);
                return ok(S_OK);
            }
            let bytes = host.and_then(|host| crate::win32::slow::blocking(ctx, || program_font(&host)));
            match bytes {
                Some(bytes) => {
                    let key = path.to_uppercase();
                    let added = add_set(ctx, vec![(path, bytes, Origin::Local)]);
                    ctx.shared.borrow_mut().ext.get_mut::<State>().paths.insert(key, added);
                    let object = new_object(ctx, memory, added, Object::File(0));
                    put_ptr(memory, arg(3), object);
                    ok(S_OK)
                }
                None => {
                    put_ptr(memory, arg(3), 0);
                    ok(DWRITE_E_FILENOTFOUND)
                }
            }
        }
        (Object::Factory, "CreateCustomFontFileReference") => {
            // (key, key size, loader, &file): the program's loader must be
            // registered (or be OTW's local one). Its file is read through
            // it now, into a set of its own.
            let (key, size, loader, out) = (arg(1), p(2).min(1 << 16), arg(3), arg(4));
            put_ptr(memory, out, 0);
            let key = if size == 0 { Vec::new() } else { memory.read_bytes_at(key, size as usize).unwrap_or_default() };
            if let Some((Object::Loader, _)) = object_in(ctx, loader) {
                let (file, of) = local_key(&key);
                let object = new_object(ctx, memory, of, Object::File(file));
                put_ptr(memory, out, object);
                return ok(S_OK);
            }
            if loader == 0 || !ctx.shared.borrow().ext.get::<State>().file_loaders.contains(&loader) {
                return ok(E_INVALIDARG);
            }
            let bytes = read_through_loader(ctx, memory, loader, &key).unwrap_or_default();
            let added = add_set(ctx, vec![(file_name(&bytes, 0), std::sync::Arc::new(bytes), Origin::Program { loader, key })]);
            let object = new_object(ctx, memory, added, Object::File(0));
            put_ptr(memory, out, object);
            ok(S_OK)
        }
        (Object::Factory, "CreateCustomFontCollection") => {
            // (loader, key, key size, &collection)
            let (loader, key, size, out) = (arg(1), arg(2), p(3).min(1 << 16), arg(4));
            put_ptr(memory, out, 0);
            if loader == 0 || !ctx.shared.borrow().ext.get::<State>().collection_loaders.contains(&loader) {
                return ok(E_INVALIDARG);
            }
            match custom_collection(ctx, memory, this, loader, key, size) {
                Ok(added) => {
                    let collection = collection_object(ctx, memory, added);
                    put_ptr(memory, out, collection);
                    ok(S_OK)
                }
                Err(error) => ok(error),
            }
        }
        (Object::Factory, "CreateFontFace") => {
            // (type, file count, files, index, simulations, &face): the
            // face of the file's set.
            let first = if arg(3) == 0 { 0 } else { read_ptr(memory, arg(3)) };
            let Some((Object::File(file), of)) = object_in(ctx, first) else { return ok(E_INVALIDARG) };
            let fonts = db_of(ctx, of);
            match fonts.faces.iter().position(|f| f.file == file && f.index == p(4)) {
                Some(face) => {
                    let object = face_object(ctx, memory, of, face, p(5));
                    put_ptr(memory, arg(6), object);
                    ok(S_OK)
                }
                None => {
                    put_ptr(memory, arg(6), 0);
                    ok(DWRITE_E_FILEFORMAT)
                }
            }
        }
        (Object::Factory, "CreateRenderingParams" | "CreateMonitorRenderingParams") => {
            let out = if method == "CreateRenderingParams" { arg(1) } else { arg(2) };
            let params = new_object(ctx, memory, set, Object::Params { gamma: 1.8, contrast: 0.5, cleartype: 1.0, geometry: 1, mode: 5 });
            put_ptr(memory, out, params);
            ok(S_OK)
        }
        (Object::Factory, "CreateCustomRenderingParams") => {
            // (gamma, contrast, cleartype level: XMM1-3, S0-2 or stack
            // slots, geometry, mode, &params)
            let arm64 = memory.is_arm64();
            let (geometry, mode, out) = if arm64 { (p(1), p(2), arg(3)) } else { (p(4), p(5), arg(6)) };
            let params = Object::Params {
                gamma: float_arg(memory, a, 1, 0),
                contrast: float_arg(memory, a, 2, 1),
                cleartype: float_arg(memory, a, 3, 2),
                geometry,
                mode,
            };
            let object = new_object(ctx, memory, set, params);
            put_ptr(memory, out, object);
            ok(S_OK)
        }
        (Object::Factory, "RegisterFontFileLoader" | "UnregisterFontFileLoader" | "RegisterFontCollectionLoader" | "UnregisterFontCollectionLoader") => {
            // (loader): kept, with a reference, until unregistered. OTW's
            // own local loader is registered already.
            let loader = arg(1);
            if loader == 0 {
                return ok(E_INVALIDARG);
            }
            let ours = object_in(ctx, loader).is_some();
            let files = method.ends_with("FontFileLoader");
            let registered = {
                let shared = ctx.shared.borrow();
                let state = shared.ext.get::<State>();
                ours || (if files { &state.file_loaders } else { &state.collection_loaders }).contains(&loader)
            };
            if method.starts_with("Register") {
                if registered {
                    return ok(DWRITE_E_ALREADYREGISTERED);
                }
                program_call(memory, loader, ADD_REF, &[]);
                let mut shared = ctx.shared.borrow_mut();
                let list = if files { &mut shared.ext.get_mut::<State>().file_loaders } else { &mut shared.ext.get_mut::<State>().collection_loaders };
                list.push(loader);
                return ok(S_OK);
            }
            if !registered || ours {
                return ok(E_INVALIDARG);
            }
            {
                let mut shared = ctx.shared.borrow_mut();
                let list = if files { &mut shared.ext.get_mut::<State>().file_loaders } else { &mut shared.ext.get_mut::<State>().collection_loaders };
                list.retain(|&l| l != loader);
            }
            program_call(memory, loader, RELEASE, &[]);
            ok(S_OK)
        }
        (Object::Factory, "GetGdiInterop") => {
            let interop = singleton(ctx, memory, SYSTEM, Object::Interop);
            put_ptr(memory, arg(1), interop);
            ok(S_OK)
        }
        (Object::Factory, "CreateGlyphRunAnalysis2" | "CreateGlyphRunAnalysis3") => {
            // (run, transform, rendering mode, measuring mode, grid fit
            // mode, antialias mode, origin x, origin y, &analysis): with
            // grayscale antialiasing the coverage is a 1x1 texture.
            // IDWriteFactory3's takes a DWRITE_RENDERING_MODE1, the same
            // numbers and one more; cairo 1.18 asks it alone (#2894).
            let arm64 = memory.is_arm64();
            let origin = if arm64 {
                (f32::from_bits(memory.xmm(0) as u32), f32::from_bits(memory.xmm(1) as u32))
            } else {
                (f32_at(arg(7)), f32_at(arg(8)))
            };
            let out = if arm64 { arg(7) } else { arg(9) };
            match analyse(ctx, memory, arg(1), 1.0, arg(2), p(3), origin) {
                Some(Object::Analysis { rendered, aliased }) => {
                    let aliased = aliased || p(6) == 1;
                    let object = new_object(ctx, memory, set, Object::Analysis { rendered, aliased });
                    put_ptr(memory, out, object);
                    ok(S_OK)
                }
                _ => ok(E_INVALIDARG),
            }
        }
        (Object::Factory, "TranslateColorGlyphRun") => ok(translate_colour_run(ctx, memory, a)),
        (Object::Factory, "GetSystemFontFallback") => {
            let fallback = singleton(ctx, memory, SYSTEM, Object::Fallback);
            put_ptr(memory, arg(1), fallback);
            ok(S_OK)
        }
        // ── System font fallback ──
        (Object::Fallback, "MapCharacters") => {
            // (source, position, length, base collection, base family,
            // weight, style, stretch, &mapped length, &font, &scale)
            let family = if arg(5) != 0 { wide_at(memory, arg(5)) } else { String::new() };
            let text = analysis_text(ctx, memory, arg(1), p(2), p(3));
            if text.is_empty() {
                put32(memory, arg(9), 0);
                put_ptr(memory, arg(10), 0);
                put32(memory, arg(11), 1.0f32.to_bits());
                return ok(if p(3) == 0 { S_OK } else { E_INVALIDARG });
            }
            let (mapped, face) = map_characters(db, &|face| face_data(ctx, db, face), &family, p(6), p(7), p(8), &text);
            let font = face.map_or(0, |face| new_object(ctx, memory, set, Object::Font(face)));
            if trace() {
                eprintln!("[dwrite] MapCharacters {family:?} {:?}: {mapped} to {:?}", String::from_utf16_lossy(&text), face.map(|f| &db.faces[f].full_name));
            }
            put32(memory, arg(9), mapped);
            put_ptr(memory, arg(10), font);
            put32(memory, arg(11), 1.0f32.to_bits());
            ok(S_OK)
        }
        (Object::Factory, "GetEudcFontCollection" | "CreateFontFallbackBuilder") => {
            put_ptr(memory, arg(1), 0);
            ok(E_NOTIMPL)
        }
        (Object::Factory, "CreateGlyphRunAnalysis") => {
            // (run, pixels per dip: XMM2/S0, transform, rendering mode,
            // measuring mode, origin x, origin y, &analysis)
            let arm64 = memory.is_arm64();
            let ppd = float_arg(memory, a, 2, 0);
            let origin = if arm64 {
                (f32::from_bits(memory.xmm(1) as u32), f32::from_bits(memory.xmm(2) as u32))
            } else {
                (f32_at(arg(6)), f32_at(arg(7)))
            };
            let (transform, mode, out) = if arm64 { (arg(2), p(3), arg(5)) } else { (arg(3), p(4), arg(8)) };
            match analyse(ctx, memory, arg(1), ppd, transform, mode, origin) {
                Some(analysis) => {
                    let object = new_object(ctx, memory, set, analysis);
                    put_ptr(memory, out, object);
                    ok(S_OK)
                }
                None => ok(E_INVALIDARG),
            }
        }
        // ── Font collection ──
        (Object::Collection, "GetFontFamilyCount") => ok(listed_families(ctx, this, db).len() as u64),
        // IDWriteFontCollection1's and IDWriteFontCollection2's
        // GetFontFamily give the same family object, which answers
        // IDWriteFontFamily1 and IDWriteFontFamily2 too.
        (Object::Collection, "GetFontFamily" | "GetFontFamily1" | "GetFontFamily2") => {
            put_ptr(memory, arg(2), 0);
            let Some(&family) = listed_families(ctx, this, db).get(p(1) as usize) else { return ok(E_INVALIDARG) };
            // (Removed while the program held this collection.)
            if !db.has_family(family) {
                return ok(DWRITE_E_NOFONT);
            }
            let family = new_object(ctx, memory, set, Object::Family(family));
            put_ptr(memory, arg(2), family);
            ok(S_OK)
        }
        // OTW's families are one per name, each with its weights, widths
        // and slopes: DWRITE_FONT_FAMILY_MODEL_WEIGHT_STRETCH_STYLE.
        (Object::Collection, "GetFontFamilyModel") => ok(1),
        (Object::Collection, "GetMatchingFonts") => {
            // (family name, axis values, count, &list): the family's fonts,
            // none for a name it lacks.
            let name = wide_at(memory, arg(1));
            let family = db.family_index(&name);
            let faces = family.map(|family| db.families[family].faces.clone()).unwrap_or_default();
            let list = new_object(ctx, memory, set, Object::FontList(faces));
            let list = note_named(ctx, list, family);
            put_ptr(memory, arg(4), list);
            ok(S_OK)
        }
        (Object::Collection, "GetFontSet" | "GetFontSet2") | (Object::Family(_), "GetFontSet") => {
            put_ptr(memory, arg(1), 0);
            ok(E_NOTIMPL)
        }
        (Object::Collection, "FindFamilyName") => {
            let name = wide_at(memory, arg(1));
            match db.family_index(&name).and_then(|family| listed_families(ctx, this, db).iter().position(|&f| f == family)) {
                Some(index) => {
                    put32(memory, arg(2), index as u32);
                    put32(memory, arg(3), 1);
                }
                None => {
                    put32(memory, arg(2), u32::MAX);
                    put32(memory, arg(3), 0);
                }
            }
            ok(S_OK)
        }
        (Object::Collection, "GetFontFromFontFace") => match object_in(ctx, arg(1)) {
            Some((Object::Face(face, _), of)) if of == set => {
                let font = font_of_family(ctx, memory, set, face, named(ctx, p(1)));
                put_ptr(memory, arg(2), font);
                ok(S_OK)
            }
            _ => {
                put_ptr(memory, arg(2), 0);
                ok(DWRITE_E_NOFONT)
            }
        },
        // ── Families and lists ──
        (Object::Family(_) | Object::FontList(_), "GetFontCollection") => {
            let collection = collection_object(ctx, memory, set);
            put_ptr(memory, arg(1), collection);
            ok(S_OK)
        }
        (Object::Family(family), "GetFontCount") => ok(db.families[family].faces.len() as u64),
        (Object::FontList(faces), "GetFontCount") => ok(faces.len() as u64),
        (Object::Family(family), "GetFont" | "GetFont1") => match db.families[family].faces.get(p(1) as usize) {
            Some(&face) => {
                let font = font_of_family(ctx, memory, set, face, Some(family));
                put_ptr(memory, arg(2), font);
                ok(S_OK)
            }
            None => ok(E_INVALIDARG),
        },
        (Object::FontList(faces), "GetFont") => match faces.get(p(1) as usize) {
            Some(&face) => {
                let font = font_of_family(ctx, memory, set, face, named(ctx, this));
                put_ptr(memory, arg(2), font);
                ok(S_OK)
            }
            None => ok(E_INVALIDARG),
        },
        (Object::Family(family), "GetFamilyNames") => {
            let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), db.families[family].name.clone())]));
            put_ptr(memory, arg(1), strings);
            ok(S_OK)
        }
        (Object::Family(family), "GetFirstMatchingFont") => match db.best_match(family, p(1), p(2), p(3)) {
            Some(face) => {
                let font = font_of_family(ctx, memory, set, face, Some(family));
                put_ptr(memory, arg(4), font);
                ok(S_OK)
            }
            None => ok(DWRITE_E_NOFONT),
        },
        (Object::Family(family), "GetMatchingFonts") => {
            let mut faces = db.families[family].faces.clone();
            let best = db.best_match(family, p(1), p(2), p(3));
            faces.sort_by_key(|&f| Some(f) != best);
            let list = new_object(ctx, memory, set, Object::FontList(faces));
            let list = note_named(ctx, list, Some(family));
            put_ptr(memory, arg(4), list);
            ok(S_OK)
        }
        // IDWriteFontFamily1: every font is on this machine
        // (DWRITE_LOCALITY_LOCAL).
        (Object::Family(family), "GetFontLocality") => ok(if (p(1) as usize) < db.families[family].faces.len() { 2 } else { 0 }),
        (Object::Family(family), "GetFontFaceReference") => match db.families[family].faces.get(p(1) as usize) {
            Some(&face) => {
                let reference = reference_object(ctx, memory, set, face, 0, Vec::new());
                let family = Some(family).filter(|&f| db.windows_names(face).contains(&db.families[f].name));
                let reference = note_named(ctx, reference, family);
                put_ptr(memory, arg(2), reference);
                ok(S_OK)
            }
            None => {
                put_ptr(memory, arg(2), 0);
                ok(E_INVALIDARG)
            }
        },
        // ── Fonts ──
        (Object::Font(face), "IsColorFont") => ok(u64::from(is_colour(&face_data(ctx, db, face)))),
        (Object::Font(_), "GetLocality") => ok(2),
        (Object::Font(face), "HasCharacter3") => ok(u64::from(face_data(ctx, db, face).glyph_index(p(1)) != 0)),
        (Object::Font(face), "Equals") => {
            let same = matches!(object_in(ctx, arg(1)), Some((Object::Font(f), of)) if f == face && of == set);
            ok(u64::from(same))
        }
        (Object::Font(face), "GetFontFaceReference") => {
            let reference = reference_object(ctx, memory, set, face, 0, Vec::new());
            let reference = note_named(ctx, reference, named(ctx, this));
            put_ptr(memory, arg(1), reference);
            ok(S_OK)
        }
        (Object::Font(face), "GetFontFamily") => {
            put_ptr(memory, arg(1), 0);
            let Some(family) = named(ctx, this).or_else(|| family_of(db, face)) else { return ok(DWRITE_E_NOFONT) };
            let family = new_object(ctx, memory, set, Object::Family(family));
            put_ptr(memory, arg(1), family);
            ok(S_OK)
        }
        // A variable font's instance: its weight and width axes' values.
        (Object::Face(face, _), "GetWeight" | "GetStretch") if ctx.shared.borrow().ext.get::<State>().instances.contains_key(&this) => {
            let data = face_data(ctx, db, face);
            let values = axis_values(ctx, this, &data);
            let tag = if method == "GetWeight" { b"wght" } else { b"wdth" };
            let value = data.axes().iter().zip(&values).find(|(a, _)| &a.tag == tag).map(|(_, &v)| v);
            ok(match (method, value) {
                ("GetWeight", Some(weight)) => weight.round().clamp(1.0, 999.0) as u64,
                (_, Some(width)) => u64::from(crate::win32::fontvar::stretch_of_width(width)),
                ("GetWeight", None) => db.faces[face].weight as u64,
                _ => db.faces[face].stretch as u64,
            })
        }
        (Object::Font(face) | Object::Face(face, _), "GetWeight") => ok(db.faces[face].weight as u64),
        (Object::Font(face) | Object::Face(face, _), "GetStretch") => ok(db.faces[face].stretch as u64),
        (Object::Font(face) | Object::Face(face, _), "GetStyle") => ok(db.faces[face].style as u64),
        (Object::Font(face) | Object::Face(face, _), "IsSymbolFont") => ok(u64::from(db.faces[face].symbol)),
        (Object::Font(face) | Object::Face(face, _), "GetFaceNames") => {
            let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), db.faces[face].face_name.clone())]));
            put_ptr(memory, arg(1), strings);
            ok(S_OK)
        }
        (Object::Font(face) | Object::Face(face, _), "GetInformationalStrings") => {
            let info = &db.faces[face];
            let (family, win_family) = family_names(db, face, named(ctx, this));
            let text = match p(1) {
                11 => Some(win_family),
                12 => Some(info.win_subfamily.clone()),
                13 => Some(family),
                14 => Some(info.face_name.clone()),
                16 => Some(info.full_name.clone()),
                17 => Some(info.postscript.clone()),
                _ => None,
            };
            match text {
                Some(text) => {
                    let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), text)]));
                    put_ptr(memory, arg(2), strings);
                    put32(memory, arg(3), 1);
                }
                None => {
                    put_ptr(memory, arg(2), 0);
                    put32(memory, arg(3), 0);
                }
            }
            ok(S_OK)
        }
        (Object::Font(_), "GetSimulations") => ok(0),
        (Object::Font(face), "GetMetrics") | (Object::Face(face, _), "GetMetrics") => {
            let _ = memory.write_bytes_at(arg(1), &font_metrics(&described(ctx, db, this, face)));
            ok(S_OK)
        }
        (Object::Font(face) | Object::Face(face, _), "GetMetrics1") => {
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let bytes = font_metrics1(&described(ctx, db, this, face), data.table(b"head"), data.table(b"OS/2"), |tag| metric_delta(&data, &coords, tag));
            let _ = memory.write_bytes_at(arg(1), &bytes);
            ok(S_OK)
        }
        (Object::Font(face) | Object::Face(face, _), "GetPanose") => {
            // DWRITE_PANOSE: the OS/2 table's ten bytes.
            let data = face_data(ctx, db, face);
            let panose = data.table(b"OS/2").and_then(|t| t.get(32..42)).map(<[u8]>::to_vec).unwrap_or_else(|| vec![0; 10]);
            let _ = memory.write_bytes_at(arg(1), &panose);
            ok(S_OK)
        }
        (Object::Font(face) | Object::Face(face, _), "GetUnicodeRanges") => {
            // (max, ranges, &count): one range, the characters the font
            // maps (first to last).
            let data = face_data(ctx, db, face);
            let (first, last) = mapped_range(&data);
            put32(memory, arg(3), 1);
            if p(1) < 1 {
                return ok(E_NOT_SUFFICIENT_BUFFER);
            }
            put32(memory, arg(2), first);
            put32(memory, arg(2) + 4, last);
            ok(S_OK)
        }
        (Object::Font(face) | Object::Face(face, _), "IsMonospacedFont") => {
            // The post table's isFixedPitch.
            let data = face_data(ctx, db, face);
            let fixed = data.table(b"post").and_then(|t| t.get(12..16)).is_some_and(|b| b != [0, 0, 0, 0]);
            ok(u64::from(fixed))
        }
        (Object::Font(face), "HasCharacter") => {
            let data = face_data(ctx, db, face);
            put32(memory, arg(2), u32::from(data.glyph_index(p(1)) != 0));
            ok(S_OK)
        }
        (Object::Font(face), "CreateFontFace" | "CreateFontFace3") => {
            let object = named_instance(ctx, memory, set, face, 0, Vec::new(), named(ctx, this));
            put_ptr(memory, arg(1), object);
            ok(S_OK)
        }
        // ── Localized strings ──
        (Object::Strings(list), "GetCount") => ok(list.len() as u64),
        (Object::Strings(list), "FindLocaleName") => {
            let wanted = wide_at(memory, arg(1));
            match list.iter().position(|(l, _)| l.eq_ignore_ascii_case(&wanted)) {
                Some(index) => {
                    put32(memory, arg(2), index as u32);
                    put32(memory, arg(3), 1);
                }
                None => {
                    put32(memory, arg(2), u32::MAX);
                    put32(memory, arg(3), 0);
                }
            }
            ok(S_OK)
        }
        (Object::Strings(list), "GetLocaleNameLength" | "GetStringLength") => match list.get(p(1) as usize) {
            Some((locale, text)) => {
                let length = if method == "GetLocaleNameLength" { wide(locale).len() } else { wide(text).len() };
                put32(memory, arg(2), length as u32);
                ok(S_OK)
            }
            None => ok(E_INVALIDARG),
        },
        (Object::Strings(list), "GetLocaleName" | "GetString") => match list.get(p(1) as usize) {
            Some((locale, text)) => {
                let units = if method == "GetLocaleName" { wide(locale) } else { wide(text) };
                if (p(3) as usize) <= units.len() {
                    if p(3) > 0 {
                        let _ = memory.write_bytes_at(arg(2), &[0, 0]);
                    }
                    return ok(E_NOT_SUFFICIENT_BUFFER);
                }
                put_wide(memory, arg(2), &units);
                ok(S_OK)
            }
            None => ok(E_INVALIDARG),
        },
        // ── Font faces ──
        // (DWRITE_FONT_FACE_TYPE_CFF is 0: `cff_tests`, #2443.)
        (Object::Face(face, _), "GetType") => ok(if is_collection_file(db, db.faces[face].file) { 2 } else { u64::from(!db.has_cff_outlines(face)) }),
        (Object::Face(face, _), "GetFiles") => {
            put32(memory, arg(1), 1);
            if arg(2) != 0 {
                let file = new_object(ctx, memory, set, Object::File(db.faces[face].file));
                put_ptr(memory, arg(2), file);
            }
            ok(S_OK)
        }
        (Object::Face(face, _), "GetIndex") => ok(db.faces[face].index as u64),
        (Object::Face(_, simulations), "GetSimulations") => ok(simulations as u64),
        (Object::Face(face, _), "GetGlyphCount") => ok(face_data(ctx, db, face).glyph_count() as u64),
        (Object::Face(face, _), "GetDesignGlyphMetrics") | (Object::Face(face, _), "GetGdiCompatibleGlyphMetrics") => {
            // (indices, count, metrics) — after the size arguments for the
            // GDI-compatible form.
            let (indices, count, out) = if method == "GetDesignGlyphMetrics" {
                (arg(1), p(2), arg(3))
            } else if memory.is_arm64() {
                (arg(3), p(4), arg(5))
            } else {
                (arg(5), p(6), arg(7))
            };
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            // The GDI-compatible form's advance widths are GDI's (its
            // heights and side bearings are still the design's).
            // (A CFF face's are the design's: `cff_tests`, #2443.)
            let gdi = (method != "GetDesignGlyphMetrics" && !data.is_cff()).then(|| {
                let (em, ppd) = (float_arg(memory, a, 1, 0), float_arg(memory, a, 2, 1));
                (em * if ppd > 0.0 { ppd } else { 1.0 }, p(int_at(memory, 4, 2)) != 0, coords.iter().all(|&c| c == 0.0))
            });
            // A piece of the program's glyphs at a time: its count, up to
            // 4 Gi, made 28 bytes each before anything was read (#350).
            const PIECE: u32 = 4096;
            for first in (0..count).step_by(PIECE as usize) {
                let n = (count - first).min(PIECE);
                let Some(glyphs) = memory.read_bytes_at(indices.wrapping_add(u64::from(first) * 2), n as usize * 2) else { break };
                let mut bytes = Vec::with_capacity(n as usize * 28);
                for chunk in glyphs.chunks_exact(2) {
                    let glyph = u16::from_le_bytes([chunk[0], chunk[1]]);
                    let mut metrics = data.glyph_metrics_at(glyph, &coords);
                    if let Some((ppem, natural, fitted)) = gdi {
                        let design = metrics[1];
                        metrics[1] = gdi_advance(&data, glyph, design, ppem, natural, fitted);
                        // The side bearings and heights as Windows
                        // measures them at that size (#967), at the
                        // font's own instance.
                        let gdi_box = gdi_advance_pixels(&data, glyph, design, ppem, natural, fitted).filter(|_| fitted).and_then(|(pixels, whole)| gdi_box(&data, glyph, whole, pixels, natural));
                        if let Some([left, top, right, bottom]) = gdi_box {
                            (metrics[0], metrics[2], metrics[3], metrics[5]) = (left, right, top, bottom);
                        }
                    }
                    for value in metrics {
                        bytes.extend_from_slice(&value.to_le_bytes());
                    }
                }
                if memory.write_bytes_at(out.wrapping_add(u64::from(first) * 28), &bytes).is_none() {
                    break;
                }
            }
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGlyphRunOutline") => {
            // (em size: XMM1/S0, indices, advances, offsets, count, sideways,
            // right to left, sink)
            let arm64 = memory.is_arm64();
            let em = float_arg(memory, a, 1, 0);
            // The arrays and the sink whole (#1666).
            let (indices, advances, offsets, count, rtl, sink) = if arm64 {
                (arg(1), arg(2), arg(3), p(4).min(4096), p(6) != 0, arg(7))
            } else {
                (arg(2), arg(3), arg(4), p(5).min(4096), p(7) != 0, arg(8))
            };
            if sink == 0 || indices == 0 {
                return ok(E_INVALIDARG);
            }
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let scale = em / data.units_per_em as f32;
            let mut figures = Vec::new();
            let mut pen = 0.0f32;
            for i in 0..count {
                let i = u64::from(i);
                let glyph = memory.read_bytes_at(indices + i * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
                let advance = if advances != 0 {
                    f32::from_bits(u32_at(memory, advances + i * 4).unwrap_or(0))
                } else {
                    data.advance_at(glyph, &coords) as f32 * scale
                };
                let (dx, dy) = if offsets != 0 {
                    (f32::from_bits(u32_at(memory, offsets + i * 8).unwrap_or(0)), f32::from_bits(u32_at(memory, offsets + i * 8 + 4).unwrap_or(0)))
                } else {
                    (0.0, 0.0)
                };
                // Right to left, the pen goes left: each glyph is drawn
                // left of where the previous one began.
                let x = if rtl { -(pen + advance) - dx } else { pen + dx };
                let at = |fx: f32, fy: f32| (x + fx * scale, -dy - fy * scale);
                // (A CFF glyph's own cubics, in the font's order: #2443.)
                figures.extend(if data.is_cff() { crate::win32::ttfont::glyph_figures(&data, glyph, &coords, at) } else { outline_figures(&data.outline_at(glyph, &coords), at) });
                pen += advance;
            }
            feed_sink(ctx, memory, sink, &figures);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGlyphIndices") => {
            let data = face_data(ctx, db, face);
            let codes = memory.read_bytes_at(arg(1), p(2) as usize * 4).unwrap_or_default();
            let glyphs: Vec<u8> = codes
                .chunks_exact(4)
                .flat_map(|c| data.glyph_index(u32::from_le_bytes([c[0], c[1], c[2], c[3]])).to_le_bytes())
                .collect();
            let _ = memory.write_bytes_at(arg(3), &glyphs);
            if trace() {
                let codes: Vec<u32> = codes.chunks_exact(4).take(12).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                let out: Vec<u16> = glyphs.chunks_exact(2).take(12).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                eprintln!("[dwrite] face {face} ({}) GetGlyphIndices {} {codes:x?} -> {out:?}", db.faces[face].family, p(2));
            }
            ok(S_OK)
        }
        (Object::Face(face, _), "TryGetFontTable") => {
            // (tag, &data, &size, &context, &exists): the tag's bytes in order.
            let tag = p(1).to_le_bytes();
            match font_table(ctx, memory, set, db, face, &tag) {
                Some((block, length)) => {
                    put_ptr(memory, arg(2), block);
                    put32(memory, arg(3), length);
                    put_ptr(memory, arg(4), block);
                    put32(memory, arg(5), 1);
                }
                None => {
                    put_ptr(memory, arg(2), 0);
                    put32(memory, arg(3), 0);
                    put_ptr(memory, arg(4), 0);
                    put32(memory, arg(5), 0);
                }
            }
            ok(S_OK)
        }
        // (context): the table stays, for the next TryGetFontTable (as the
        // font file Windows' pointer is into stays mapped).
        (Object::Face(..), "ReleaseFontTable") => ok(0),
        (Object::Face(..), "GetRecommendedRenderingMode") => {
            // (em size, pixels per dip, measuring mode, params, &mode)
            let out = if memory.is_arm64() { arg(3) } else { arg(5) };
            put32(memory, out, 5); // NATURAL_SYMMETRIC
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGdiCompatibleMetrics") => {
            let out = if memory.is_arm64() { arg(2) } else { arg(4) };
            let _ = memory.write_bytes_at(out, &font_metrics(&described(ctx, db, this, face)));
            ok(S_OK)
        }
        // ── IDWriteFontFace1 to IDWriteFontFace5 (#358) ──
        (Object::Face(face, _), "GetGdiCompatibleMetrics1") => {
            // (em size, pixels per dip, transform, &metrics1)
            let out = arg(int_at(memory, 4, 2));
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let bytes = font_metrics1(&described(ctx, db, this, face), data.table(b"head"), data.table(b"OS/2"), |tag| metric_delta(&data, &coords, tag));
            let _ = memory.write_bytes_at(out, &bytes);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetCaretMetrics") => {
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let mut caret = caret_metrics(data.table(b"hhea"));
            if data.table(b"hhea").is_some_and(|t| t.len() >= 24) {
                for (value, tag) in caret.iter_mut().zip([b"hcrs", b"hcrn", b"hcof"]) {
                    *value = (i32::from(*value) + metric_delta(&data, &coords, tag)).clamp(-0x8000, 0x7FFF) as i16;
                }
            }
            let bytes: Vec<u8> = caret.iter().flat_map(|v| v.to_le_bytes()).collect();
            let _ = memory.write_bytes_at(arg(1), &bytes);
            ok(0)
        }
        (Object::Face(face, _), "GetDesignGlyphAdvances") => {
            // (count, indices, &advances, sideways): advance widths, or
            // heights sideways, in design units.
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let at = if p(4) != 0 { 4 } else { 1 };
            per_glyph(memory, arg(2), p(1), arg(3), 4, |g, _| data.glyph_metrics_at(g, &coords)[at].to_le_bytes().to_vec());
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGdiCompatibleGlyphAdvances") => {
            // (em size, pixels per dip, transform, natural, sideways,
            // count, indices, &advances)
            let (em, ppd) = (float_arg(memory, a, 1, 0), float_arg(memory, a, 2, 1));
            let at = |position: usize| arg(int_at(memory, position, 2));
            let (natural, sideways, count, indices, out) = (at(4) as u32 != 0, at(5) as u32 != 0, at(6) as u32, at(7), at(8));
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let (metric, ppem) = (if sideways { 4 } else { 1 }, em * if ppd > 0.0 { ppd } else { 1.0 });
            let fitted = !sideways && coords.iter().all(|&c| c == 0.0);
            per_glyph(memory, indices, count, out, 4, |g, _| {
                gdi_advance(&data, g, data.glyph_metrics_at(g, &coords)[metric], ppem, natural, fitted).to_le_bytes().to_vec()
            });
            ok(S_OK)
        }
        (Object::Face(face, _), "GetKerningPairAdjustments") => {
            // (count, indices, &adjustments): each glyph's kerning with the
            // next; the last's 0.
            let data = face_data(ctx, db, face);
            let kern = data.table(b"kern").unwrap_or(&[]);
            per_glyph(memory, arg(2), p(1), arg(3), 4, |g, next| next.map_or(0, |n| kern_adjustment(kern, g, n)).to_le_bytes().to_vec());
            ok(S_OK)
        }
        (Object::Face(face, _), "HasKerningPairs") => {
            let data = face_data(ctx, db, face);
            let kern = data.table(b"kern").unwrap_or(&[]);
            ok(u64::from(kern_subtables(kern).iter().any(|&(_, count)| count > 0)))
        }
        (Object::Face(..), "GetRecommendedRenderingMode1") => {
            // (em size, dpi x, dpi y, transform, sideways, threshold,
            // measuring mode, &mode)
            let out = arg(int_at(memory, 8, 3));
            put32(memory, out, 5); // NATURAL_SYMMETRIC
            ok(S_OK)
        }
        (Object::Face(..), "GetRecommendedRenderingMode2" | "GetRecommendedRenderingMode3") => {
            // (em size, dpi x, dpi y, transform, sideways, threshold,
            // measuring mode, params, &mode, &grid fit): grid fitting
            // for the GDI measuring modes only.
            let at = |position: usize| arg(int_at(memory, position, 3));
            let (measuring, mode, grid) = (at(7) as u32, at(9), at(10));
            put32(memory, mode, 5); // NATURAL_SYMMETRIC
            put32(memory, grid, if measuring == 0 { 1 } else { 2 }); // DISABLED, ENABLED
            ok(S_OK)
        }
        (Object::Face(..), "GetVerticalGlyphVariants") => {
            // (count, nominal, &vertical): no vertical forms (no GSUB
            // 'vert' lookups are applied): each glyph is its own.
            per_glyph(memory, arg(2), p(1), arg(3), 2, |g, _| g.to_le_bytes().to_vec());
            ok(S_OK)
        }
        (Object::Face(..), "HasVerticalGlyphVariants") => ok(0),
        // Colour glyphs (#369): COLR layers coloured from CPAL palettes.
        (Object::Face(face, _), "IsColorFont") => ok(u64::from(is_colour(&face_data(ctx, db, face)))),
        (Object::Face(face, _), "GetColorPaletteCount" | "GetPaletteEntryCount") => {
            let data = face_data(ctx, db, face);
            let (palettes, entries) = data.table(b"CPAL").and_then(colr::palettes).unwrap_or((0, 0));
            ok(u64::from(if method == "GetColorPaletteCount" { palettes } else { entries }))
        }
        (Object::Face(face, _), "GetPaletteEntries") => {
            // (palette, first entry, count, &DWRITE_COLOR_F entries)
            let data = face_data(ctx, db, face);
            let Some(cpal) = data.table(b"CPAL") else { return ok(DWRITE_E_NOCOLOR) };
            let (palettes, entries) = colr::palettes(cpal).unwrap_or((0, 0));
            if p(1) >= u32::from(palettes) {
                return ok(DWRITE_E_NOCOLOR);
            }
            if u64::from(p(2)) + u64::from(p(3)) > u64::from(entries) {
                return ok(E_INVALIDARG);
            }
            let bytes: Vec<u8> = (p(2)..p(2) + p(3))
                .flat_map(|e| colr::colour(cpal, p(1) as u16, e as u16).unwrap_or_default())
                .flat_map(f32::to_le_bytes)
                .collect();
            let _ = memory.write_bytes_at(arg(4), &bytes);
            ok(S_OK)
        }
        // A reference to the face (and its instance), and its font
        // resource.
        (Object::Face(face, simulations), "GetFontFaceReference") => {
            let values = ctx.shared.borrow().ext.get::<State>().instances.get(&this).cloned().unwrap_or_default();
            let reference = reference_object(ctx, memory, set, face, simulations, values);
            let reference = note_named(ctx, reference, named(ctx, this));
            put_ptr(memory, arg(1), reference);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetFontResource") => {
            let resource = new_object(ctx, memory, set, Object::Resource(face));
            put_ptr(memory, arg(1), resource);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetFamilyNames") => {
            let name = family_name_of(db, face, named(ctx, this));
            let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), name)]));
            put_ptr(memory, arg(1), strings);
            ok(S_OK)
        }
        (Object::Face(face, _), "HasCharacter") => ok(u64::from(face_data(ctx, db, face).glyph_index(p(1)) != 0)),
        // Every font is on the machine: nothing is downloaded.
        (Object::Face(..), "IsCharacterLocal" | "IsGlyphLocal") => ok(1),
        (Object::Face(..), "AreCharactersLocal" | "AreGlyphsLocal") => {
            put32(memory, arg(4), 1);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGlyphImageFormats") => ok(u64::from(image_formats(&face_data(ctx, db, face)))),
        (Object::Face(face, _), "GetGlyphImageFormatsOfGlyph") => {
            // (glyph, first ppem, last ppem, &formats)
            let formats = glyph_image_formats(&face_data(ctx, db, face), p(1) as u16);
            put32(memory, arg(4), formats);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGlyphImageData") => {
            // (glyph, ppem, format, &data, &context). Only SVG and bitmap
            // data: outlines and COLR layers are E_INVALIDARG, as is more
            // than one format; a glyph without the format has empty data.
            // DWRITE_GLYPH_IMAGE_DATA: a pointer, three UINT32s, a size
            // and four points.
            let size = if memory.ptr_size() == 8 { 64 } else { 56 };
            if arg(4) != 0 {
                let _ = memory.write_bytes_at(arg(4), &vec![0; size]);
            }
            put_ptr(memory, arg(5), 0);
            let format = p(3);
            if format.count_ones() != 1 || format & (FORMAT_TRUETYPE | FORMAT_CFF | FORMAT_COLR) != 0 {
                return ok(E_INVALIDARG);
            }
            let data = face_data(ctx, db, face);
            let document = data.table(b"SVG ").and_then(|t| colr::svg_document(t, p(1) as u16));
            if let (FORMAT_SVG, Some((offset, length, id)), true) = (format, document, arg(4) != 0) {
                if let Some((table, _)) = font_table(ctx, memory, set, db, face, b"SVG ") {
                    // The document, in design units: its em is the font's.
                    let ps = u64::from(memory.ptr_size());
                    let upem = u32::from(data.units_per_em);
                    put_ptr(memory, arg(4), table + offset as u32);
                    for (at, value) in [(0, length as u32), (4, id as u32), (8, upem), (12, upem), (16, upem)] {
                        put32(memory, arg(4) + ps + at, value);
                    }
                    put_ptr(memory, arg(5), table + offset as u32);
                }
            }
            ok(S_OK)
        }
        (Object::Face(..), "ReleaseGlyphImageData") => ok(0),
        // ── Variable fonts' axes and instances (#374) ──
        (Object::Face(face, _) | Object::Reference(face, _) | Object::Resource(face), "GetFontAxisValueCount" | "GetFontAxisCount") => {
            // From `fvar` alone, not the face's whole file (#1993).
            ok(axes_of(ctx, db, face).len() as u64)
        }
        (Object::Face(face, _) | Object::Resource(face), "HasVariations") => {
            // Firefox asks it of every face it makes (#1993).
            ok(u64::from(axes_of(ctx, db, face).iter().any(|a| a.min < a.max)))
        }
        (Object::Face(face, _) | Object::Reference(face, _) | Object::Resource(face), "GetFontAxisValues" | "GetDefaultFontAxisValues") => {
            // (&values, count): DWRITE_FONT_AXIS_VALUEs, a tag and a FLOAT,
            // in the font's axis order: the face's own (a resource's:
            // its defaults).
            let data = face_data(ctx, db, face);
            let axes = data.axes();
            if (p(2) as usize) < axes.len() {
                return ok(E_NOT_SUFFICIENT_BUFFER);
            }
            let values = if kind == Kind::Resource { axes.iter().map(|a| a.default).collect() } else { axis_values(ctx, this, &data) };
            let bytes: Vec<u8> = axes.iter().zip(&values).flat_map(|(a, v)| [axis_tag(a.tag).to_le_bytes(), v.to_le_bytes()].concat()).collect();
            let _ = memory.write_bytes_at(arg(1), &bytes);
            ok(S_OK)
        }
        (Object::Resource(face), "GetFontAxisRanges") => {
            // (&ranges, count): DWRITE_FONT_AXIS_RANGEs, a tag, the
            // minimum and the maximum.
            let axes = face_data(ctx, db, face).axes();
            if (p(2) as usize) < axes.len() {
                return ok(E_NOT_SUFFICIENT_BUFFER);
            }
            let bytes: Vec<u8> = axes.iter().flat_map(|a| [axis_tag(a.tag).to_le_bytes(), a.min.to_le_bytes(), a.max.to_le_bytes()].concat()).collect();
            let _ = memory.write_bytes_at(arg(1), &bytes);
            ok(S_OK)
        }
        (Object::Resource(face), "GetFontAxisAttributes") => {
            // DWRITE_FONT_AXIS_ATTRIBUTES_VARIABLE (1) for an axis with a
            // range, HIDDEN (2) for one fvar hides.
            let axes = face_data(ctx, db, face).axes();
            ok(axes.get(p(1) as usize).map_or(0, |a| u64::from(a.min < a.max) | if a.hidden { 2 } else { 0 }))
        }
        // Named values of an axis: STAT's (#392).
        (Object::Resource(face), "GetAxisValueNameCount") => ok(axis_value_names(&face_data(ctx, db, face), p(1)).len() as u64),
        (Object::Resource(face), "GetAxisNames") => {
            // (axis, &names): the axis's name from the font's name table.
            let data = face_data(ctx, db, face);
            let axes = data.axes();
            let Some(axis) = axes.get(p(1) as usize) else {
                put_ptr(memory, arg(2), 0);
                return ok(E_INVALIDARG);
            };
            let name = data
                .tables
                .get(b"name")
                .and_then(|&table| fonts::name_string(&data.data, table, axis.name_id))
                .unwrap_or_else(|| String::from_utf8_lossy(&axis.tag).into_owned());
            let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), name)]));
            put_ptr(memory, arg(2), strings);
            ok(S_OK)
        }
        (Object::Resource(face), "GetAxisValueNames") => {
            // (axis, value, &range, &names): the value's range
            // (DWRITE_FONT_AXIS_RANGE: the axis's tag, the minimum and
            // the maximum; one value's from it to it) and its name.
            let data = face_data(ctx, db, face);
            let Some(value) = axis_value_names(&data, p(1)).into_iter().nth(p(2) as usize) else {
                if arg(3) != 0 {
                    let _ = memory.write_bytes_at(arg(3), &[0; 12]);
                }
                put_ptr(memory, arg(4), 0);
                return ok(E_INVALIDARG);
            };
            if arg(3) != 0 {
                let range = [axis_tag(value.tag).to_le_bytes(), value.min.to_le_bytes(), value.max.to_le_bytes()].concat();
                let _ = memory.write_bytes_at(arg(3), &range);
            }
            let name = data.tables.get(b"name").and_then(|&table| fonts::name_string(&data.data, table, value.name_id)).unwrap_or_default();
            let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), name)]));
            put_ptr(memory, arg(4), strings);
            ok(S_OK)
        }
        // ── Font resources and face references (#369) ──
        (Object::Resource(face) | Object::Reference(face, _), "GetFontFile") => {
            let file = new_object(ctx, memory, set, Object::File(db.faces[face].file));
            put_ptr(memory, arg(1), file);
            ok(S_OK)
        }
        (Object::Resource(face) | Object::Reference(face, _), "GetFontFaceIndex") => ok(db.faces[face].index as u64),
        (Object::Resource(face), "CreateFontFace" | "CreateFontFaceReference") => {
            // (simulations, axis values, count, &face or &reference): the
            // instance at the values asked for, the rest the defaults.
            let axes = face_data(ctx, db, face).axes();
            let values = asked_values(memory, arg(2), p(3), &axes);
            let object = if method == "CreateFontFace" {
                instance_object(ctx, memory, set, face, p(1), values)
            } else {
                reference_object(ctx, memory, set, face, p(1), values)
            };
            put_ptr(memory, arg(4), object);
            ok(S_OK)
        }
        (Object::Reference(face, simulations), "CreateFontFace" | "CreateFontFace1") => {
            let values = ctx.shared.borrow().ext.get::<State>().instances.get(&this).cloned().unwrap_or_default();
            let object = named_instance(ctx, memory, set, face, simulations, values, named(ctx, this));
            put_ptr(memory, arg(1), object);
            ok(S_OK)
        }
        (Object::Reference(face, _), "CreateFontFaceWithSimulations") => {
            let values = ctx.shared.borrow().ext.get::<State>().instances.get(&this).cloned().unwrap_or_default();
            let object = named_instance(ctx, memory, set, face, p(1), values, named(ctx, this));
            put_ptr(memory, arg(2), object);
            ok(S_OK)
        }
        (Object::Reference(face, simulations), "Equals") => {
            let same = matches!(object_in(ctx, arg(1)), Some((Object::Reference(f, s), of)) if f == face && s == simulations && of == set)
                && same_instance(ctx, this, p(1));
            ok(u64::from(same))
        }
        (Object::Reference(_, simulations), "GetSimulations") => ok(u64::from(simulations)),
        (Object::Reference(face, _), "GetLocalFileSize" | "GetFileSize") => ok(db.files.get(db.faces[face].file).map_or(0, |f| f.size)),
        (Object::Reference(..), "GetFileTime") => {
            put64(memory, arg(1), 0x01D0_0000_0000_0000);
            ok(S_OK)
        }
        // Every font is on the machine: DWRITE_LOCALITY_LOCAL, nothing to
        // download.
        (Object::Reference(..), "GetLocality") => ok(2),
        (Object::Reference(..), "EnqueueFontDownloadRequest" | "EnqueueCharacterDownloadRequest" | "EnqueueGlyphDownloadRequest" | "EnqueueFileFragmentDownloadRequest") => ok(S_OK),
        // ── Colour glyph runs (#369) ──
        (Object::ColorRuns { count, .. }, "MoveNext") => {
            let mut shared = ctx.shared.borrow_mut();
            let next = match shared.ext.get_mut::<State>().objects.get_mut(&this) {
                Some((Object::ColorRuns { current, .. }, ..)) => {
                    let next = current.map_or(0, |c| c.saturating_add(1)).min(count);
                    *current = Some(next);
                    next
                }
                _ => count,
            };
            drop(shared);
            put32(memory, arg(1), u32::from(next < count));
            ok(S_OK)
        }
        (Object::ColorRuns { block, count, stride, current }, "GetCurrentRun" | "GetCurrentRun1") => match current {
            Some(index) if index < count => {
                put_ptr(memory, arg(1), block + index * stride);
                ok(S_OK)
            }
            _ => {
                put_ptr(memory, arg(1), 0);
                ok(E_NOT_VALID_STATE)
            }
        },
        (Object::Face(face, simulations), "Equals") => {
            let same = matches!(object_in(ctx, arg(1)), Some((Object::Face(f, s), of)) if f == face && s == simulations && of == set)
                && same_instance(ctx, this, p(1));
            ok(u64::from(same))
        }
        // ── Files, the loader, streams ──
        (Object::File(file), "GetReferenceKey") => {
            // The program's key for a file of its loader's; else the local
            // loader's: the file's index and its set's.
            let key = match origin(ctx, set, file) {
                Origin::Program { key, .. } => key,
                Origin::Local => [(file as u32).to_le_bytes(), (set as u32).to_le_bytes()].concat(),
            };
            let block = ctx.shared.borrow_mut().heap.alloc((key.len() as u32).max(1)).unwrap_or(0);
            let _ = memory.write_bytes(block, &key);
            put_ptr(memory, arg(1), block);
            put32(memory, arg(2), key.len() as u32);
            ok(S_OK)
        }
        (Object::File(file), "GetLoader") => {
            let loader = match origin(ctx, set, file) {
                Origin::Program { loader, .. } => {
                    program_call(memory, loader, ADD_REF, &[]);
                    loader
                }
                Origin::Local => u64::from(singleton(ctx, memory, SYSTEM, Object::Loader)),
            };
            if arg(1) != 0 {
                write_ptr(memory, arg(1), loader);
            }
            ok(S_OK)
        }
        (Object::File(file), "Analyze") => {
            // Faces of the file, not its variable fonts' named instances.
            let faces = db.faces.iter().filter(|f| f.file == file && f.instance.is_empty()).count() as u32;
            let collection = is_collection_file(db, file);
            put32(memory, arg(1), u32::from(faces > 0));
            // A file with CFF outlines: DWRITE_FONT_FILE_TYPE_CFF (1) and
            // DWRITE_FONT_FACE_TYPE_CFF (0), #2443.
            let cff = db.faces.iter().position(|f| f.file == file).is_some_and(|face| db.has_cff_outlines(face));
            put32(memory, arg(2), if collection { 3 } else if cff { 1 } else { 2 }); // TRUETYPE(_COLLECTION) file type
            put32(memory, arg(3), if collection { 2 } else { u32::from(!cff) });
            put32(memory, arg(4), faces);
            ok(S_OK)
        }
        (Object::Loader, _) if arg(1) == 0 => ok(E_INVALIDARG),
        (Object::Loader, "CreateStreamFromKey") => {
            let key = memory.read_bytes_at(arg(1), p(2).min(8) as usize).unwrap_or_default();
            let (file, of) = local_key(&key);
            let stream = new_object(ctx, memory, of, Object::Stream(file));
            put_ptr(memory, arg(3), stream);
            ok(S_OK)
        }
        (Object::Loader, "GetFilePathLengthFromKey" | "GetFilePathFromKey") => {
            let key = memory.read_bytes_at(arg(1), p(2).min(8) as usize).unwrap_or_default();
            let (file, of) = local_key(&key);
            let fonts = db_of(ctx, of);
            let Some(info) = fonts.files.get(file) else { return ok(E_INVALIDARG) };
            // A file of a path the program named has that path; one a user
            // installed is where it was installed (#2475).
            let system = if of == SYSTEM { fonts::installed::guest_path(&fonts, file) } else { None };
            let path = wide(system.as_deref().unwrap_or(&info.guest_name));
            if method == "GetFilePathLengthFromKey" {
                put32(memory, arg(3), path.len() as u32);
                return ok(S_OK);
            }
            if (p(4) as usize) <= path.len() {
                return ok(E_NOT_SUFFICIENT_BUFFER);
            }
            put_wide(memory, arg(3), &path);
            ok(S_OK)
        }
        (Object::Loader, "GetLastWriteTimeFromKey") => {
            put64(memory, arg(3), 0x01D0_0000_0000_0000);
            ok(S_OK)
        }
        (Object::Stream(file), "ReadFileFragment") => {
            // (&start, offset, size, &context)
            let base = file_view(ctx, memory, set, db, file);
            let size = db.files.get(file).map(|f| f.size).unwrap_or(0);
            if base == 0 || arg(2).saturating_add(arg(3)) > size {
                return ok(E_FAIL);
            }
            put_ptr(memory, arg(1), base + arg(2) as u32);
            put_ptr(memory, arg(4), 0);
            ok(S_OK)
        }
        (Object::Stream(_), "ReleaseFileFragment") => ok(0),
        (Object::Stream(file), "GetFileSize") => {
            put64(memory, arg(1), db.files.get(file).map(|f| f.size).unwrap_or(0));
            ok(S_OK)
        }
        (Object::Stream(_), "GetLastWriteTime") => {
            put64(memory, arg(1), 0x01D0_0000_0000_0000);
            ok(S_OK)
        }
        // ── Rendering parameters ──
        (Object::Params { gamma, contrast, cleartype, geometry, mode }, _) => {
            let float = |memory: &mut dyn GuestMemory, value: f32| {
                if memory.ptr_size() == 4 {
                    // In EAX, for the vtable entry's code to put on the
                    // x87 stack (`RESULT_FLOAT_THIS`).
                    return Some(ApiOutcome::new(value.to_bits(), count));
                }
                memory.set_xmm0(value.to_bits() as u64);
                Some(ApiOutcome::wide(0, count))
            };
            match method {
                "GetGamma" => float(memory, gamma),
                "GetEnhancedContrast" => float(memory, contrast),
                "GetClearTypeLevel" => float(memory, cleartype),
                "GetPixelGeometry" => ok(geometry as u64),
                _ => ok(mode as u64),
            }
        }
        // ── Glyph run analyses ──
        (Object::Analysis { rendered, aliased }, "GetAlphaTextureBounds") => {
            // Aliased runs have a 1×1 texture, the others a 3×1 one.
            let wanted = (p(1) == 0) == aliased;
            let rect = if wanted && !rendered.coverage.is_empty() {
                [rendered.left, rendered.top, rendered.right, rendered.bottom]
            } else {
                [0; 4]
            };
            let bytes: Vec<u8> = rect.iter().flat_map(|v| v.to_le_bytes()).collect();
            let _ = memory.write_bytes_at(arg(2), &bytes);
            ok(S_OK)
        }
        (Object::Analysis { rendered, aliased }, "CreateAlphaTexture") => {
            // (type, bounds, buffer, size)
            let bounds = memory.read_bytes_at(arg(2), 16).unwrap_or_else(|| vec![0; 16]);
            let field = |i: usize| i32::from_le_bytes(bounds[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
            let (left, top, right, bottom) = (field(0), field(1), field(2), field(3));
            let channels = if p(1) == 0 { 1 } else { 3 };
            let side = |a: i32, b: i32| (i64::from(b) - i64::from(a)).max(0) as usize;
            let (w, h) = (side(left, right), side(top, bottom));
            if w.saturating_mul(h).saturating_mul(channels) > p(4) as usize {
                return ok(E_NOT_SUFFICIENT_BUFFER);
            }
            let wanted = (p(1) == 0) == aliased;
            let width = (rendered.right - rendered.left).max(0) as usize;
            // The program's buffer zeroed in place, then the rendered
            // rows written into it one at a time: the bounds are the
            // program's, up to its buffer of 4 GiB (#350).
            if memory.fill_bytes_at(arg(3), 0, w * h * channels).is_none() {
                return ok(E_INVALIDARG);
            }
            if wanted {
                let two_level = if aliased { aliased_coverage(&rendered.coverage, width) } else { Vec::new() };
                let (left, top) = (i64::from(left), i64::from(top));
                let (r_left, r_top) = (i64::from(rendered.left), i64::from(rendered.top));
                let rows = i64::from(rendered.bottom - rendered.top).max(0);
                // The columns of the bounds the rendered ones cover.
                let x_from = (r_left - left).max(0);
                let x_to = (r_left + width as i64 - left).min(w as i64);
                for sy in 0..rows {
                    let y = sy + r_top - top;
                    if y < 0 || y >= h as i64 || x_from >= x_to {
                        continue;
                    }
                    let mut row = Vec::with_capacity((x_to - x_from) as usize * channels);
                    for x in x_from..x_to {
                        let sx = (left + x - r_left) as usize;
                        let at = sy as usize * width + sx;
                        let value = if aliased { two_level[at] } else { rendered.coverage[at] };
                        row.extend(core::iter::repeat_n(value, channels));
                    }
                    let at = (y as usize * w + x_from as usize) * channels;
                    let _ = memory.write_bytes_at(arg(3).wrapping_add(at as u64), &row);
                }
            }
            ok(S_OK)
        }
        (Object::Analysis { .. }, "GetAlphaBlendParams") => {
            for (index, value) in [(2usize, 1.8f32), (3, 0.5), (4, 1.0)] {
                put32(memory, arg(index), value.to_bits());
            }
            ok(S_OK)
        }
        // ── GDI interop ──
        (Object::Interop, "CreateFontFromLOGFONT") => match face_for_logfont(memory, arg(1)) {
            Some(face) => {
                let font = new_object(ctx, memory, set, Object::Font(face));
                put_ptr(memory, arg(2), font);
                ok(S_OK)
            }
            None => ok(DWRITE_E_NOFONT),
        },
        // (hdc, &face): the face of the font selected into the DC (Qt 6
        // draws its text through it; without it, no text showed).
        (Object::Interop, "CreateFontFaceFromHdc") => {
            let font = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName("GetCurrentObject".into()), &[p(1), 6], 0).map_or(0, |o| o.value);
            let block = ctx.shared.borrow_mut().heap.alloc(LOGFONTW_SIZE).unwrap_or(0);
            let got = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName("GetObjectW".into()), &[font, LOGFONTW_SIZE, block], 0).map_or(0, |o| o.value);
            let face = if got == 0 { None } else { face_for_logfont(memory, u64::from(block)) };
            ctx.shared.borrow_mut().heap.free(block);
            match face {
                Some(face) => {
                    let object = face_object(ctx, memory, set, face, 0);
                    put_ptr(memory, arg(2), object);
                    ok(S_OK)
                }
                None => {
                    put_ptr(memory, arg(2), 0);
                    ok(E_FAIL)
                }
            }
        }
        (Object::Interop, "ConvertFontToLOGFONT") => match object_in(ctx, arg(1)) {
            Some((Object::Font(face), of)) => {
                let db = db_of(ctx, of);
                let family = family_name_of(&db, face, named(ctx, p(1)));
                logfont(memory, arg(2), &db.faces[face], &family);
                put32(memory, arg(3), 1);
                ok(S_OK)
            }
            _ => ok(E_INVALIDARG),
        },
        (Object::Interop, "ConvertFontFaceToLOGFONT") => match object_in(ctx, arg(1)) {
            Some((Object::Face(face, _), of)) => {
                let db = db_of(ctx, of);
                let family = family_name_of(&db, face, named(ctx, p(1)));
                logfont(memory, arg(2), &db.faces[face], &family);
                ok(S_OK)
            }
            _ => ok(E_INVALIDARG),
        },
        // ── Bitmap render targets (#1980) ──
        (Object::Interop, "CreateBitmapRenderTarget") => ok(target::create(ctx, memory, a)),
        (Object::BitmapTarget, method) => match target::call(ctx, memory, method, a) {
            text::Answer::Value(value) => ok(value),
            text::Answer::Float(value) => {
                if memory.ptr_size() == 4 {
                    // In EAX, for `RESULT_FLOAT_THIS`.
                    return Some(ApiOutcome::new(value.to_bits(), count));
                }
                memory.set_xmm0(value.to_bits() as u64);
                ok(0)
            }
        },
        // ── Text analysis (#439) ──
        (Object::Factory, "CreateTextAnalyzer") => {
            let analyzer = singleton(ctx, memory, SYSTEM, Object::Analyzer);
            put_ptr(memory, arg(1), analyzer);
            ok(S_OK)
        }
        (Object::Factory, "CreateNumberSubstitution") => {
            // (method, locale, ignore user override, &substitution)
            if p(1) > 4 || arg(2) == 0 {
                put_ptr(memory, arg(4), 0);
                return ok(E_INVALIDARG);
            }
            let substitution = new_object(ctx, memory, SYSTEM, Object::NumberSubstitution { method: p(1) });
            put_ptr(memory, arg(4), substitution);
            ok(S_OK)
        }
        (Object::Analyzer, method) if analyzer::implemented(method) => ok(analyzer::call(ctx, memory, method, a)),
        // ── Text formats and layouts (#1948) ──
        (Object::Factory, "CreateTextFormat" | "CreateTextFormat6" | "CreateTextLayout" | "CreateGdiCompatibleTextLayout" | "CreateTypography" | "CreateEllipsisTrimmingSign") => {
            ok(text::factory(ctx, memory, method, a))
        }
        (Object::TextFormat | Object::TextLayout | Object::Typography | Object::InlineObject, method) => match text::call(ctx, memory, kind, method, a) {
            text::Answer::Value(value) => ok(value),
            text::Answer::Float(value) => {
                if memory.ptr_size() == 4 {
                    // In EAX, for the vtable entry's code to put on the
                    // x87 stack (`RESULT_FLOAT_THIS`).
                    return Some(ApiOutcome::new(value.to_bits(), count));
                }
                memory.set_xmm0(value.to_bits() as u64);
                ok(0)
            }
        },
        (_, method) => {
            if trace() || crate::win32::stub_missing() {
                eprintln!("[dwrite] {kind_name}.{method} is not implemented");
            }
            if method == "CreateTextAnalyzer" {
                put_ptr(memory, arg(1), 0);
            }
            ok(E_NOTIMPL)
        }
    }
}
