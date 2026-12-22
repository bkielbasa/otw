//! A LOGFONT's output precision and the fields GetObject gives back
//! (#1415): `testdata/out1415-windows.txt` is what scripts/windows-oracle/
//! raster1290.c round `out1415` printed on Windows Server 2025 (run
//! 51117862291; Server 2022 the same, line for line): for the raster
//! names, a few TrueType names, the vector fonts, a name no font has and
//! no name at ANSI, DEFAULT and EASTEUROPE_CHARSET, lfHeight 0 and -11
//! and every lfOutPrecision 0 to 10, the face GetTextFaceW answers,
//! TEXTMETRICW and GetObjectW's and GetObjectA's LOGFONT of the HFONT;
//! the same of LOGFONTs with odd values in every field ("back"); the
//! stock fonts' LOGFONTs and EnumFontFamiliesExW's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/out1415-windows.txt");

const TRUETYPE: u8 = 4;

/// A LOGFONT's fields as the probe prints them: height, width,
/// escapement, orientation, weight, italic, underline, strike-out,
/// charset, output and clip precision, quality, pitch and family.
#[derive(Clone, Debug, PartialEq)]
struct Fields {
    numbers: [i32; 13],
    face: String,
}

/// An `out` or `back` line: the LOGFONT asked for (GetObjectW gave it
/// back as it was: `get_object_gives_every_field_back`) and what Windows
/// gave.
struct Line {
    tag: String,
    asked: Fields,
    face: String,
    tm_charset: u8,
    pitch: u8,
    /// tmHeight, tmAscent, tmInternalLeading, tmAveCharWidth,
    /// tmMaxCharWidth, tmWeight.
    tm: [i32; 6],
    sizes: (u32, u32),
    /// GetObjectA's precisions, quality, pitch and family, and face.
    ansi: ([i32; 4], String),
}

fn numbers<const N: usize>(words: &[&str]) -> [i32; N] {
    let values: Vec<i32> = words[..N].iter().map(|w| w.parse().unwrap()).collect();
    values.try_into().unwrap()
}

fn after<'a>(words: &'a [&'a str], key: &str) -> &'a [&'a str] {
    &words[words.iter().position(|w| *w == key).unwrap_or_else(|| panic!("{key}")) + 1..]
}

/// `"FACE"` pieces: the words between the quoted names, and the names.
fn quoted(line: &str) -> (Vec<Vec<&str>>, Vec<&str>) {
    let parts: Vec<&str> = line.split('"').collect();
    let words = parts.iter().step_by(2).map(|p| p.split_whitespace().collect()).collect();
    (words, parts.iter().skip(1).step_by(2).copied().collect())
}

fn measured() -> Vec<Line> {
    WINDOWS
        .lines()
        .filter(|l| l.starts_with("out ") || l.starts_with("back "))
        .map(|line| {
            // tag "ASKED" cs .. got "FACE" tmcs .. lf .. "FACE" a .. "FACE"
            let (words, names) = quoted(line);
            let got = &words[2];
            let lf = after(got, "lf");
            let tm: [i32; 5] = numbers(after(got, "tm"));
            let [size, size_a] = numbers(after(got, "obj"));
            Line {
                tag: words[0][0].to_string(),
                asked: Fields { numbers: numbers(lf), face: names[2].to_string() },
                face: names[1].to_string(),
                tm_charset: after(got, "tmcs")[0].parse().unwrap(),
                pitch: after(got, "ptf")[0].parse().unwrap(),
                tm: [tm[0], tm[1], tm[2], tm[3], tm[4], after(got, "wt")[0].parse().unwrap()],
                sizes: (size as u32, size_a as u32),
                ansi: (numbers(after(&words[3], "a")), names[3].to_string()),
            }
        })
        .collect()
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
}

/// LOGFONTW of `fields`.
fn logfont_w(fields: &Fields) -> Vec<u8> {
    let n = &fields.numbers;
    let mut bytes: Vec<u8> = n[..5].iter().flat_map(|v| v.to_le_bytes()).collect();
    bytes.extend(n[5..].iter().map(|&v| v as u8));
    let mut face: Vec<u16> = fields.face.encode_utf16().collect();
    face.resize(32, 0);
    bytes.extend(face.iter().flat_map(|c| c.to_le_bytes()));
    bytes
}

fn fields_of(bytes: &[u8], wide: bool) -> Fields {
    let i = |at: usize| i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let mut numbers = [0; 13];
    for (k, v) in numbers.iter_mut().take(5).enumerate() {
        *v = i(k * 4);
    }
    for k in 5..13 {
        numbers[k] = i32::from(bytes[20 + k - 5]);
    }
    let face = if wide {
        let units: Vec<u16> = bytes[28..92].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
        String::from_utf16(&units).unwrap()
    } else {
        String::from_utf8(bytes[28..60].iter().copied().take_while(|&b| b != 0).collect()).unwrap()
    };
    Fields { numbers, face }
}

/// An HFONT made by CreateFontIndirectW of the line's LOGFONT.
fn font(ctx: &ApiContext, memory: &mut Sparse, line: &Line) -> u32 {
    let _ = memory.write_bytes(0x200, &logfont_w(&line.asked));
    call(ctx, memory, "CreateFontIndirectW", &[0x200])
}

/// Windows gives back every field as the program gave it: the output and
/// clip precisions, the orientation apart from the escapement, values no
/// constant has (lfOutPrecision 11 and 255) and a charset the font does
/// not have, and lfItalic, lfUnderline and lfStrikeOut of 2, 255 and 7
/// (#1424).
#[test]
fn get_object_gives_every_field_back() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let lines = measured();
    assert_eq!(lines.iter().filter(|l| l.tag == "out").count(), 19 * 3 * 2 * 11);
    assert_eq!(lines.iter().filter(|l| l.tag == "back").count(), 3 * 7);
    for line in &lines {
        assert_eq!(line.sizes, (92, 60), "Windows");
        let n = &line.asked.numbers;
        assert_eq!((line.ansi.0.to_vec(), line.ansi.1.as_str()), (n[9..13].to_vec(), line.asked.face.as_str()), "Windows: GetObjectA's are the same");
        let hfont = font(&ctx, &mut memory, line);
        assert_eq!(call(&ctx, &mut memory, "GetObjectW", &[hfont, 92, 0x400]), 92);
        let expected = line.asked.clone();
        assert_eq!(fields_of(&memory.read_bytes(0x400, 92).unwrap(), true), expected);
        assert_eq!(call(&ctx, &mut memory, "GetObjectA", &[hfont, 60, 0x500]), 60);
        assert_eq!(fields_of(&memory.read_bytes(0x500, 60).unwrap(), false), expected);
        call(&ctx, &mut memory, "DeleteObject", &[hfont]);
    }
    assert!(ctx.shared.borrow().gdi.font_styles.is_empty(), "the bytes go with the font");
}

/// CreateFontW keeps them as CreateFontIndirectW does.
#[test]
fn create_font_keeps_the_orientation_and_the_precisions() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let face: Vec<u8> = "Arial\0".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    let _ = memory.write_bytes(0x300, &face);
    let args = [(-13i32) as u32, 5, 450, 900, 700, 0, 0, 0, 238, 7, 0x10, 6, 0x22, 0x300];
    let hfont = call(&ctx, &mut memory, "CreateFontW", &args);
    assert_eq!(call(&ctx, &mut memory, "GetObjectW", &[hfont, 92, 0x400]), 92);
    let got = fields_of(&memory.read_bytes(0x400, 92).unwrap(), true);
    assert_eq!(got, Fields { numbers: [-13, 5, 450, 900, 700, 0, 0, 0, 238, 7, 0x10, 6, 0x22], face: "Arial".into() });
}

fn text_face(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> String {
    let length = call(ctx, memory, "GetTextFaceA", &[hdc, 64, 0x700]);
    String::from_utf8(memory.read_bytes(0x700, length.saturating_sub(1) as usize).unwrap()).unwrap()
}

/// TEXTMETRICW: the charset, pitch and family and `Line::tm`.
fn metrics(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> (u8, u8, [i32; 6]) {
    assert_eq!(call(ctx, memory, "GetTextMetricsW", &[hdc, 0xA00]), 1);
    let tm = memory.read_bytes(0xA00, 60).unwrap();
    let i = |at: usize| i32::from_le_bytes(tm[at..at + 4].try_into().unwrap());
    (tm[56], tm[55], [i(0), i(4), i(12), i(20), i(24), i(28)])
}

/// The names whose font OTW gives as Windows does whatever the output
/// precision: the raster fonts' (`RASTER_FACES`), Arial's, Times New
/// Roman's and Courier New's, a name no font has and no name. (Tahoma
/// and MS Shell Dlg are OTW's own stand-ins, the vector fonts drawn in
/// a TrueType face: `faces_but_the_stand_ins_follow_the_output_precision`
/// leaves their metrics out.)
fn followed(line: &Line) -> bool {
    !matches!(line.asked.face.as_str(), "Tahoma" | "MS Shell Dlg" | "Modern" | "Roman" | "Script")
}

/// OUT_TT_ONLY_PRECIS makes every raster and vector font's name a name
/// no font has (Arial here, at ANSI, DEFAULT and EASTEUROPE_CHARSET),
/// OUT_PS_ONLY_PRECIS every name the System font (its cell of 16, bold,
/// ANSI_CHARSET, whatever the height and charset asked); the other
/// values change nothing. GetTextFace answers it, TMPF_TRUETYPE says
/// which it is.
#[test]
fn the_mapper_follows_the_output_precision() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let truetype = !crate::win32::fonts::db().faces.is_empty();
    let mut checked = 0;
    let mut wrong = Vec::new();
    for line in measured().iter().filter(|l| followed(l) || l.asked.numbers[9] == 10) {
        let hfont = font(&ctx, &mut memory, line);
        let hdc = call(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        call(&ctx, &mut memory, "SelectObject", &[hdc, hfont]);
        let what = format!("{} {:?}", line.tag, line.asked);
        let face = text_face(&ctx, &mut memory, hdc);
        if face != line.face {
            wrong.push(format!("face {face} for {}: {what}", line.face));
        }
        let (tm_charset, pitch, tm) = metrics(&ctx, &mut memory, hdc);
        let raster = crate::win32::gdi::RASTER_FACES.contains(&line.face.as_str());
        if (raster || truetype) && pitch & TRUETYPE != line.pitch & TRUETYPE {
            wrong.push(format!("pitch {pitch} for {}: {what}", line.pitch));
        }
        // (A raster font asked for at DEFAULT_CHARSET: tmCharSet its own
        // on Windows, the one asked in OTW, whatever the precision: #1428.)
        let raster_default = raster && line.asked.numbers[8] == 1;
        if (raster || truetype) && !raster_default && tm_charset != line.tm_charset {
            wrong.push(format!("charset {tm_charset} for {}: {what}", line.tm_charset));
        }
        // The System font OUT_PS_ONLY_PRECIS gives. (tmMaxCharWidth: OTW's
        // System face's own 15 for Windows' 14; System asked for by name
        // at -11 has OTW's internal leading: #1428.)
        if line.asked.numbers[9] == 10 && (tm[..4].to_vec(), tm[5]) != (line.tm[..4].to_vec(), line.tm[5]) {
            wrong.push(format!("tm {tm:?} for {:?}: {what}", line.tm));
        }
        call(&ctx, &mut memory, "DeleteDC", &[hdc]);
        call(&ctx, &mut memory, "DeleteObject", &[hfont]);
        checked += 1;
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(checked, 14 * 3 * 2 * 11 + 5 * 3 * 2 + 3 * 7);
}

/// The vector fonts are a name no font has under OUT_TT_ONLY_PRECIS too:
/// Arial at DEFAULT_CHARSET, where they are themselves otherwise.
#[test]
fn a_vector_font_under_out_tt_only_precis_is_a_name_no_font_has() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    for line in measured().iter().filter(|l| matches!(l.asked.face.as_str(), "Modern" | "Roman" | "Script") && l.asked.numbers[9] == 7) {
        let hfont = font(&ctx, &mut memory, line);
        let hdc = call(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        call(&ctx, &mut memory, "SelectObject", &[hdc, hfont]);
        assert_eq!(line.face, "Arial", "Windows");
        assert_eq!(text_face(&ctx, &mut memory, hdc), "Arial", "{:?}", line.asked);
        call(&ctx, &mut memory, "DeleteDC", &[hdc]);
        call(&ctx, &mut memory, "DeleteObject", &[hfont]);
    }
}

/// `LogFont`'s own answers: under OUT_TT_ONLY_PRECIS no raster font, and
/// Tms Rmn the name no font has (Arial) where it is itself without it;
/// under OUT_PS_ONLY_PRECIS the System font.
#[test]
fn out_tt_only_precis_is_no_raster_font_and_out_ps_only_precis_the_system_font() {
    let lf = |name: &str, charset, out_precision| LogFont { charset, out_precision, ..LogFont::named(name.as_bytes(), -11, 400) };
    for name in RASTER_FACES {
        let charset = if name == "Terminal" { 255 } else { 0 };
        assert!(lf(name, charset, 0).raster(), "{name}");
        assert!(lf(name, charset, 6).raster(), "{name}");
        assert!(!lf(name, charset, OUT_TT_ONLY_PRECIS).raster(), "{name}");
        assert_eq!(lf(name, charset, OUT_TT_ONLY_PRECIS).raster_elsewhere(), "Arial", "{name}");
    }
    assert_eq!(lf("Tms Rmn", 238, OUT_TT_ONLY_PRECIS).raster_elsewhere(), "Times New Roman");
    let ps = lf("Arial", 238, OUT_PS_ONLY_PRECIS).realized();
    assert_eq!((ps.face.as_slice(), ps.cell_height(), ps.weight, ps.charset), (&b"System"[..], 16, 700, 0));
    assert!(ps.raster());
    assert_eq!(lf("Arial", 238, 9).realized(), lf("Arial", 238, 9));
}

/// The stock fonts' LOGFONTs as GetObjectW gives them, every field:
/// OEM_FIXED_FONT Terminal 12 x 8, ANSI_FIXED_FONT Courier 12 x 9,
/// ANSI_VAR_FONT MS Sans Serif 12 x 9, SYSTEM_FONT and
/// DEVICE_DEFAULT_FONT System 16 x 7, SYSTEM_FIXED_FONT Fixedsys 15 x 8,
/// their pitches and families, precisions and quality (#1415, #1425).
#[test]
fn the_stock_fonts_logfonts_are_windows() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let mut checked = 0;
    for line in WINDOWS.lines().filter(|l| l.starts_with("stock ")) {
        let (words, names) = quoted(line);
        let stock: u32 = words[0][1].parse().unwrap();
        if stock == 15 {
            continue; // DEFAULT_PALETTE
        }
        let windows = Fields { numbers: numbers(after(&words[0], "lf")), face: names[0].to_string() };
        let handle = call(&ctx, &mut memory, "GetStockObject", &[stock]);
        assert_eq!(call(&ctx, &mut memory, "GetObjectW", &[handle, 92, 0x400]), 92);
        assert_eq!(fields_of(&memory.read_bytes(0x400, 92).unwrap(), true), windows, "stock {stock}");
        assert_eq!(call(&ctx, &mut memory, "GetObjectA", &[handle, 60, 0x500]), 60);
        assert_eq!(fields_of(&memory.read_bytes(0x500, 60).unwrap(), false), windows, "stock {stock}");
        checked += 1;
    }
    assert_eq!(checked, 7);
}

const STOCK: &str = include_str!("testdata/stock1425-windows.txt");

/// A `real` or `copy` line of round stock1425: the stock font (or a font
/// made from its own LOGFONT) on a DC: GetTextFaceW, TEXTMETRICW's
/// height, ascent, descent, internal and external leading, average and
/// maximum width, weight, the extents of "Hello, World" and "X".
struct Realized {
    copy: bool,
    stock: u32,
    face: String,
    tm: [i32; 8],
    hello: [i32; 2],
    x: [i32; 2],
}

fn realized() -> Vec<Realized> {
    let mut lines = Vec::new();
    for line in STOCK.lines() {
        if line == "memdc" {
            break; // a memory DC's are the screen's, line for line
        }
        if !(line.starts_with("real ") || line.starts_with("copy ")) {
            continue;
        }
        let (words, names) = quoted(line);
        let got = &words[1];
        let tm: [i32; 7] = numbers(after(got, "tm"));
        lines.push(Realized {
            copy: words[0][0] == "copy",
            stock: words[0][1].parse().unwrap(),
            face: names[0].to_string(),
            tm: [tm[0], tm[1], tm[2], tm[3], tm[4], tm[5], tm[6], after(got, "wt")[0].parse().unwrap()],
            hello: numbers(after(got, "ext")),
            x: numbers(after(got, "x")),
        });
    }
    lines
}

/// TEXTMETRICW's height, ascent, descent, internal and external leading,
/// average and maximum width and weight.
fn realized_tm(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> [i32; 8] {
    assert_eq!(call(ctx, memory, "GetTextMetricsW", &[hdc, 0xA00]), 1);
    let tm = memory.read_bytes(0xA00, 60).unwrap();
    let i = |at: usize| i32::from_le_bytes(tm[at..at + 4].try_into().unwrap());
    [i(0), i(4), i(8), i(12), i(16), i(20), i(24), i(28)]
}

fn extent(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, text: &str) -> [i32; 2] {
    // (GetTextExtentPoint32A of the ASCII text: Windows measured the W
    // call, whose extents of ASCII are the A call's.)
    memory.write_bytes(0xC00, text.as_bytes()).unwrap();
    assert_eq!(call(ctx, memory, "GetTextExtentPoint32A", &[hdc, 0xC00, text.len() as u32, 0xB00]), 1);
    let size = memory.read_bytes(0xB00, 8).unwrap();
    [i32::from_le_bytes(size[..4].try_into().unwrap()), i32::from_le_bytes(size[4..].try_into().unwrap())]
}

/// What each stock font draws with, and a font made by CreateFontIndirect
/// of the stock font's own LOGFONT (programs do GetObject of the stock
/// font, then CreateFontIndirect): on Windows the two are the same font
/// (measured: raster1290.c round stock1425, #1425), and in OTW the same
/// bitmap face. ANSI_VAR_FONT's and ANSI_FIXED_FONT's LOGFONT says 12
/// high, the font they realize is the cell of 13 (`LogFont::drawn_cell`).
/// Where OTW's bitmap face is the size of Windows' font (MS Sans Serif,
/// System, MS Shell Dlg) its height, ascent, descent, average width,
/// weight and the extents are Windows'; Courier's cell is Windows' height,
/// drawn in OTW's proportional face. (Not yet Windows': the internal
/// leading of the cell of 13, 3 for 2, the maximum widths, Terminal's
/// cell of 11 for 12 and Fixedsys' 16 for 15, which OTW has no face of,
/// and the fixed fonts' widths: #1428, #1455.)
#[test]
fn a_stock_font_and_a_font_of_its_logfont_realize_as_on_windows() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let lines = realized();
    assert_eq!(lines.len(), 14);
    let mut wrong = Vec::new();
    let mut real = std::collections::HashMap::new();
    for line in &lines {
        let handle = call(&ctx, &mut memory, "GetStockObject", &[line.stock]);
        let hfont = if line.copy {
            assert_eq!(call(&ctx, &mut memory, "GetObjectW", &[handle, 92, 0x400]), 92);
            call(&ctx, &mut memory, "CreateFontIndirectW", &[0x400])
        } else {
            handle
        };
        let hdc = call(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        call(&ctx, &mut memory, "SelectObject", &[hdc, hfont]);
        let what = format!("{} {}", if line.copy { "copy" } else { "real" }, line.stock);
        let face = text_face(&ctx, &mut memory, hdc);
        let tm = realized_tm(&ctx, &mut memory, hdc);
        let (hello, x) = (extent(&ctx, &mut memory, hdc, "Hello, World"), extent(&ctx, &mut memory, hdc, "X"));
        if face != line.face {
            wrong.push(format!("{what}: face {face} for {}", line.face));
        }
        let sized = matches!(line.stock, 11 | 12 | 13 | 14 | 17);
        if sized && tm[..3] != line.tm[..3] {
            wrong.push(format!("{what}: tm {:?} for {:?}", &tm[..3], &line.tm[..3]));
        }
        let drawn = matches!(line.stock, 12 | 13 | 14 | 17);
        if drawn && ([tm[5], tm[7]], hello, x) != ([line.tm[5], line.tm[7]], line.hello, line.x) {
            wrong.push(format!("{what}: average and weight {:?}, extents {hello:?} {x:?} for {:?} {:?} {:?}", [tm[5], tm[7]], [line.tm[5], line.tm[7]], line.hello, line.x));
        }
        let got = (face, tm, hello, x);
        if line.copy {
            assert_eq!(Some(&got), real.get(&line.stock), "{what}: the stock font's own");
        } else {
            real.insert(line.stock, got);
        }
        call(&ctx, &mut memory, "DeleteDC", &[hdc]);
        if line.copy {
            call(&ctx, &mut memory, "DeleteObject", &[hfont]);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// MS Sans Serif and Courier at any lfHeight from -12 to 13 are drawn in
/// the cell of 13, their smallest size (measured: hfont1255.c, #1255: the
/// `pick` lines of both, tmHeight 13); 14 high is the face nearest it.
#[test]
fn ms_sans_serif_and_courier_are_never_smaller_than_their_cell_of_13() {
    for name in ["MS Sans Serif", "Courier"] {
        for height in (-12..=13).filter(|&h| h != 0) {
            let lf = LogFont::named(name.as_bytes(), height, 400);
            assert_eq!((lf.drawn_cell(), lf.face().height), (lf.cell_height().max(13), 13), "{name} {height}");
        }
    }
    let terminal = LogFont { charset: 255, ..LogFont::named(b"Terminal", 8, 400) };
    assert_eq!(terminal.drawn_cell(), 8, "Terminal has smaller sizes");
    let greek = LogFont { charset: 161, ..LogFont::named(b"MS Sans Serif", 8, 400) };
    assert_eq!(greek.drawn_cell(), 8, "not the raster font at GREEK_CHARSET");
}

/// Guest memory that keeps the LOGFONT each EnumFontFamilies callback
/// is given.
struct Recording {
    memory: Sparse,
    seen: Vec<(u32, Vec<u8>)>,
}

impl crate::win32::GuestMemory for Recording {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn call_guest_wide(&mut self, _func: u32, args: &[u64]) -> Option<u64> {
        let lf = self.memory.read_bytes(args[0] as u32, 92)?;
        self.seen.push((args[2] as u32, lf));
        Some(1)
    }
}

/// EnumFontFamiliesExW's LOGFONT of each family OTW enumerates: Windows'
/// output and clip precisions, quality and pitch and family
/// (OUT_STROKE_PRECIS for a TrueType font, OUT_STRING_PRECIS for a raster
/// one, CLIP_STROKE_PRECIS, DRAFT_QUALITY).
#[test]
fn enumerated_families_have_windows_precisions() {
    let ctx = ApiContext::default();
    let mut windows: Vec<(String, u32, Fields)> = Vec::new();
    let mut of = String::new();
    for line in WINDOWS.lines() {
        let (words, names) = quoted(line);
        if line.starts_with("enumof ") {
            of = names[0].to_string();
        } else if line.starts_with("enum ") {
            windows.push((of.clone(), words[0][2].parse().unwrap(), Fields { numbers: numbers(after(&words[0], "lf")), face: names[0].to_string() }));
        }
    }
    let mut checked = 0;
    for name in ["Arial", "Courier New", "MS Sans Serif", "Times New Roman", "System", "Wingdings"] {
        let mut memory = Recording { memory: Sparse::new(4), seen: Vec::new() };
        let request = EnumRequest::new(EnumCall::Ex, Some(name.as_bytes().to_vec()), 1);
        enum_font_families(&ctx, &mut memory, &request, 0x1000, 0, true);
        let (kind, lf) = memory.seen.first().unwrap_or_else(|| panic!("{name}"));
        let got = fields_of(lf, true);
        let (_, windows_kind, first) = windows.iter().find(|(of, _, _)| of == name).unwrap();
        assert_eq!((kind, &got.face), (windows_kind, &first.face), "{name}");
        assert_eq!(got.numbers[9..13], first.numbers[9..13], "{name}");
        checked += 1;
    }
    assert_eq!(checked, 6);
}
