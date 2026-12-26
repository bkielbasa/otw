//! An image list's 32-bit images with partial alpha (#2105): how they are
//! kept, drawn (every ImageList_DrawEx style and colour, DrawIndirect's
//! ILS_ALPHA, overlays), given out (GetIcon, a stream) and made of others
//! (ReplaceIcon, Merge, Duplicate, Copy), with comctl32 6 and 5, replayed
//! from Windows: `scripts/windows-oracle/il2105.c`, run 51738733437 of
//! bkielbasa/otw on Windows Server 2022 x64 (Server 2025 printed the same
//! but for its highlight colour, 0x0078D4 as OTW's, to 2022's 0x0078D7,
//! which `Bench` therefore sets); kept as `testdata/il2105v6-windows.txt`, `il2105v5-windows.txt` and
//! the "blend" runs `il2105v6blend-windows.txt`, `il2105v5blend-windows.txt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

const V6: &str = include_str!("../testdata/il2105v6-windows.txt");
const V5: &str = include_str!("../testdata/il2105v5-windows.txt");
const V6_BLEND: &str = include_str!("../testdata/il2105v6blend-windows.txt");
const V5_BLEND: &str = include_str!("../testdata/il2105v5blend-windows.txt");

const W: u32 = 8;
const H: u32 = 4;
/// The probe's image: one value a column (0xAARRGGBB), every row alike.
const COLUMN: [u32; 8] = [0x00FF_00FF, 0xFF00_0000, 0x8040_2010, 0x40C0_8040, 0x7F20_4080, 0x01FF_FFFF, 0xFE10_2030, 0xFF12_3456];
/// The "ramp" image's alphas, row by row (black, the last seven 0x808080).
const RAMP: [u8; 32] = [
    0x40, 0x7F, 0x80, 0x81, 0x88, 0x90, 0x98, 0xA0, 0xA8, 0xB0, 0xB8, 0xC0, 0xC8, 0xD0, 0xD8, 0xE0, 0xE8, 0xF0, 0xF4, 0xF8, 0xFA, 0xFB, 0xFC, 0xFD, 0xFE, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF,
];
const BMI: u32 = 0x1_0000;
const BITS_OUT: u32 = 0x1_0100;
const MASK_ROWS: u32 = 0x1_0200;
const PARAMS: u32 = 0x1_0400;
const ICONINFO: u32 = 0x1_0600;

/// A line of a section: its label, its first number (decimal: a draw's
/// answer, an index) and the hexadecimal values after its colon.
struct Line<'a> {
    label: &'a str,
    number: Option<u32>,
    values: Vec<u32>,
}

/// The lines of section `[name]`.
fn lines<'a>(text: &'a str, name: &str) -> Vec<Line<'a>> {
    let header = format!("[{name}]");
    text.lines()
        .skip_while(|line| *line != header)
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter(|line| line.starts_with("  ") && !line.starts_with("    "))
        .map(|line| {
            let (head, values) = line.split_once(':').map_or((line, Vec::new()), |(head, v)| (head, v.split_whitespace().filter_map(|v| u32::from_str_radix(v, 16).ok()).collect()));
            let mut words = head.split_whitespace();
            let label = words.next().unwrap();
            Line { label, number: words.find_map(|w| w.parse().ok()), values }
        })
        .collect()
}

/// Line `label` of `lines`: its number and its last 8 values (none: no
/// such line, or one without 8 values).
fn line(lines: &[Line<'_>], label: &str) -> Option<(Option<u32>, Vec<u32>)> {
    lines.iter().find(|l| l.label == label).map(|l| (l.number, l.values[l.values.len().saturating_sub(8)..].to_vec()))
}

/// The last 8 values of line `label` (it has them).
fn pixels_of(lines: &[Line<'_>], label: &str) -> Vec<u32> {
    let (_, values) = line(lines, label).unwrap_or_else(|| panic!("{label} measured"));
    assert_eq!(values.len(), 8, "{label}");
    values
}

/// The number of line `label`.
fn number_of(lines: &[Line<'_>], label: &str) -> u32 {
    line(lines, label).and_then(|(n, _)| n).unwrap_or_else(|| panic!("{label} measured"))
}

/// A "blend" section's draws: each label and its 4 rows of 8 pixels.
fn blend_lines<'a>(text: &'a str, name: &str) -> Vec<(&'a str, Vec<u32>)> {
    let header = format!("[{name}]");
    let body: Vec<&str> = text.lines().skip_while(|line| *line != header).skip(1).take_while(|line| !line.starts_with('[')).collect();
    body.chunks(5).map(|chunk| (chunk[0].split_whitespace().next().unwrap(), chunk[1..].iter().flat_map(|row| row.split_whitespace().map(|v| u32::from_str_radix(v, 16).unwrap())).collect())).collect()
}

/// The bytes of section `[name]`'s stream dump.
fn stream_bytes(text: &str, name: &str) -> Vec<u8> {
    let header = format!("[{name}]");
    text.lines()
        .skip_while(|line| *line != header)
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter(|line| line.starts_with("    ") && line.contains(':'))
        .flat_map(|line| line.split_once(':').unwrap().1.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect::<Vec<_>>())
        .collect()
}

/// Row 1 (from the top) of the BMP at `at` in an image list stream, its
/// first 8 pixels (32 bits: 0xAARRGGBB; 24: 0xRRGGBB; 1: the row's first
/// byte), and where the next BMP is.
fn bmp_row1(bytes: &[u8], at: usize) -> (Vec<u32>, usize) {
    let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    let (width, height, bits) = (u32_at(at + 18) as usize, u32_at(at + 22) as usize, u16::from_le_bytes([bytes[at + 28], bytes[at + 29]]) as usize);
    let stride = (width * bits).div_ceil(32) * 4;
    let start = at + u32_at(at + 10) as usize;
    let row = &bytes[start + (height - 2) * stride..][..stride];
    let pixels = match bits {
        32 => (0..8).map(|x| u32::from_le_bytes(row[x * 4..x * 4 + 4].try_into().unwrap())).collect(),
        24 => (0..8).map(|x| u32::from(row[x * 3 + 2]) << 16 | u32::from(row[x * 3 + 1]) << 8 | u32::from(row[x * 3])).collect(),
        _ => vec![u32::from(row[0])],
    };
    (pixels, start + stride * height)
}

/// A process with comctl32 6 (`v6`) or 5, `ptr`-byte pointers, and a 16 x
/// 8 32-bit bitmap selected into a DC, as the probe draws into.
struct Bench {
    ctx: ApiContext,
    memory: Sparse,
    ptr: u32,
    dc: u32,
    target: u32,
    v6: bool,
}

impl Bench {
    fn new(v6: bool, ptr: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        // (COLOR_HIGHLIGHT of the machine the lines are from.)
        assert!(V6.lines().any(|l| l == "highlight D77800"));
        user::session_small::set_colour(13, 0x0078D7);
        let memory = Sparse::new(ptr);
        let mut bench = Bench { ctx, memory, ptr, dc: 0, target: 0, v6 };
        bench.dc = bench.gdi("CreateCompatibleDC", &[0]);
        bench.target = bench.gdi("CreateBitmap", &[16, 8, 1, 32, 0]);
        bench.gdi("SelectObject", &[bench.dc, bench.target]);
        let brush = bench.gdi("CreateSolidBrush", &[0x00F0_F0F0]);
        bench.gdi("SelectObject", &[bench.dc, brush]);
        bench
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.memory, dll, &ImportName::ByName(name.into()), args, 0).unwrap().value
    }

    fn gdi(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("GDI32.dll", name, args)
    }

    fn api(&mut self, name: &str, args: &[u32]) -> u32 {
        dispatch(&self.ctx, &mut self.memory, name, args).unwrap().value
    }

    /// A 32-bit top-down DIB section of `pixels` (0xAARRGGBB).
    fn section(&mut self, pixels: &[u32]) -> u32 {
        let mut bmi: Vec<u8> = [40u32, W, (-(H as i32)) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
        bmi.extend(1u16.to_le_bytes());
        bmi.extend(32u16.to_le_bytes());
        bmi.extend([0u8; 24]);
        self.memory.write_bytes(BMI, &bmi);
        self.memory.write_bytes(BITS_OUT, &[0; 8]);
        let section = self.gdi("CreateDIBSection", &[0, BMI, 0, BITS_OUT, 0, 0]);
        assert_ne!(section, 0);
        let bits = if self.ptr == 8 { self.memory.read_u64(BITS_OUT).unwrap() as u32 } else { self.memory.read_u32(BITS_OUT).unwrap() };
        for (i, &p) in pixels.iter().enumerate() {
            self.memory.write_u32(bits + 4 * i as u32, p);
        }
        section
    }

    /// The probe's image, every alpha 0 for `alpha` false.
    fn image(&mut self, alpha: bool) -> u32 {
        let pixels: Vec<u32> = (0..W * H).map(|i| COLUMN[(i % W) as usize]).map(|p| if alpha { p } else { p & 0xFF_FFFF }).collect();
        self.section(&pixels)
    }

    /// The probe's mask: 1 in columns 0 and 3.
    fn mask(&mut self) -> u32 {
        self.memory.write_bytes(MASK_ROWS, &[0x90, 0].repeat(H as usize));
        self.gdi("CreateBitmap", &[W, H, 1, 1, MASK_ROWS])
    }

    /// A list made with `flags` given `bitmap` by ImageList_Add (`how` 1:
    /// with the mask) or ImageList_AddMasked(0xFF00FF) (`how` 2).
    fn list_of(&mut self, flags: u32, bitmap: u32, how: u32) -> u32 {
        let list = self.api("ImageList_Create", &[W, H, flags, 4, 4]);
        let added = match how {
            1 => {
                let mask = self.mask();
                self.api("ImageList_Add", &[list, bitmap, mask])
            }
            2 => self.api("ImageList_AddMasked", &[list, bitmap, 0x00FF_00FF]),
            _ => self.api("ImageList_Add", &[list, bitmap, 0]),
        };
        assert_eq!(added, 0);
        list
    }

    fn fill(&mut self) {
        self.gdi("PatBlt", &[self.dc, 0, 0, 16, 8, 0x00F0_0021]);
    }

    /// The target's rows `rows`, 8 pixels each (24 bits with comctl32 5,
    /// whose alpha OTW does not keep as Windows does).
    fn pixels(&self, rows: core::ops::Range<i32>) -> Vec<u32> {
        let shared = self.ctx.shared.borrow();
        let surface = shared.gdi.bitmap_surface(self.target).unwrap();
        let keep = if self.v6 { u32::MAX } else { 0xFF_FFFF };
        rows.flat_map(|y| (0..8).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y).unwrap() & keep).collect()
    }

    fn draw_ex(&mut self, list: u32, index: u32, bk: u32, fg: u32, style: u32) -> u32 {
        self.fill();
        let dc = self.dc;
        self.api("ImageList_DrawEx", &[list, index, dc, 0, 0, W, H, bk, fg, style])
    }

    /// ImageList_DrawIndirect of image 0, cx and cy the image's, the
    /// colours CLR_DEFAULT, in this process's IMAGELISTDRAWPARAMS.
    fn indirect(&mut self, list: u32, style: u32, state: u32, frame: u32) -> u32 {
        self.fill();
        let p = self.ptr;
        let dc_at = (p + p + 4).next_multiple_of(p);
        let rest = dc_at + p;
        let size = (rest + 52).next_multiple_of(p);
        self.memory.write_bytes(PARAMS, &[0; 96]);
        for (offset, value) in [(0, size), (p, list), (p + p, 0), (dc_at, self.dc), (rest + 8, W), (rest + 12, H), (rest + 24, CLR_DEFAULT), (rest + 28, CLR_DEFAULT), (rest + 32, style), (rest + 40, state), (rest + 44, frame)] {
            self.memory.write_u32(PARAMS + offset, value);
        }
        self.api("ImageList_DrawIndirect", &[PARAMS])
    }

    fn list(&self, handle: u32) -> ImageList {
        self.ctx.shared.borrow().ext.get::<ImageLists>()[&handle].clone()
    }

    /// The probe's draw `label` of image 0 of `list`: its answer and the
    /// target's row 1; None for a label that is no draw.
    fn draw(&mut self, list: u32, label: &str) -> Option<(u32, Vec<u32>)> {
        const DEFAULT: u32 = CLR_DEFAULT;
        let (bk, fg, style) = match label {
            "normal" => (DEFAULT, DEFAULT, 0),
            "normal-bk-red" => (0xFF, DEFAULT, 0),
            "normal-bk-none" => (CLR_NONE, DEFAULT, 0),
            "transparent-bk-red" => (0xFF, DEFAULT, 1),
            "transparent" => (DEFAULT, DEFAULT, 1),
            "blend25" => (DEFAULT, DEFAULT, 2),
            "blend50" => (DEFAULT, DEFAULT, 4),
            "blend50-fg-blue" => (DEFAULT, 0x00FF_0000, 4),
            "blend50-fg-none" => (DEFAULT, CLR_NONE, 4),
            "mask" => (DEFAULT, DEFAULT, 0x10),
            "image" => (DEFAULT, DEFAULT, 0x20),
            "preservealpha" => (DEFAULT, DEFAULT, 0x1000),
            "listbk-green-normal" | "listbk-green-transp" => {
                self.api("ImageList_SetBkColor", &[list, 0x0000_FF00]);
                let ok = self.draw_ex(list, 0, DEFAULT, DEFAULT, u32::from(label.ends_with("transp")));
                self.api("ImageList_SetBkColor", &[list, CLR_NONE]);
                return Some((ok, self.pixels(1..2)));
            }
            "indirect-normal" | "indirect-alpha80" => {
                let ok = if label == "indirect-normal" { self.indirect(list, 0, 0, 0) } else { self.indirect(list, 0, 0x8, 0x80) };
                return Some((ok, self.pixels(1..2)));
            }
            _ => return None,
        };
        let ok = self.draw_ex(list, 0, bk, fg, style);
        Some((ok, self.pixels(1..2)))
    }
}

/// The probe's list `name`: its flags, whether its bitmap has alpha, and
/// how it was added; None for a list OTW does not replay (16, 8 and 4
/// bits: OTW keeps a list's colours whole, not at its depth).
fn made(name: &str) -> Option<(u32, bool, u32)> {
    Some(match name {
        "color32" => (0x20, true, 0),
        "color32-mask" => (0x21, true, 1),
        "color32-noalpha" => (0x20, false, 0),
        "color32-mask-noalpha" => (0x21, false, 1),
        "color24" => (0x18, true, 0),
        "color24-mask" => (0x19, true, 1),
        "color24-addmasked" => (0x19, true, 2),
        "color24-noalpha" => (0x18, false, 0),
        "color24-mask-noalpha" => (0x19, false, 1),
        _ => return None,
    })
}

const LISTS: [&str; 9] = ["color32", "color32-mask", "color32-noalpha", "color32-mask-noalpha", "color24", "color24-mask", "color24-addmasked", "color24-noalpha", "color24-mask-noalpha"];

/// Windows' value for OTW's comparison: whole with comctl32 6, the colour
/// alone with 5.
fn kept(v6: bool, values: &[u32]) -> Vec<u32> {
    values.iter().map(|v| if v6 { *v } else { v & 0xFF_FFFF }).collect()
}

/// Every draw of every list, as Windows drew it: comctl32 6 by the alpha
/// (premultiplied, the colour plus what the alpha leaves: 0x80402010 over
/// 0xF0F0F0 is 0x988880; over rgbBk red 0x9F1008; ILD_BLEND25/50 the
/// highlight mixed in where the alpha is over 0x80; ILS_ALPHA at its
/// opacity; ILD_PRESERVEALPHA the kept pixels), comctl32 5 and the lists
/// of fewer bits opaque by their mask (comctl32 6's 24-bit one given the
/// alpha bitmap: its pixels blended over white).
#[test]
fn every_draw_of_every_list_is_as_windows_draws_it() {
    for ptr in [4, 8] {
        for (text, v6) in [(V6, true), (V5, false)] {
            for name in LISTS {
                let (flags, alpha, how) = made(name).unwrap();
                let mut bench = Bench::new(v6, ptr);
                let bitmap = bench.image(alpha);
                let list = bench.list_of(flags, bitmap, how);
                let mut drawn = 0;
                for Line { label, number, values } in lines(text, name) {
                    let Some((ok, otw)) = bench.draw(list, label) else { continue };
                    drawn += 1;
                    assert_eq!(Some(ok), number, "{name} {label}");
                    assert_eq!(otw, kept(v6, &values), "comctl32 {} {name} {label} ({ptr}-byte pointers)", if v6 { 6 } else { 5 });
                }
                assert!(drawn >= 2, "{name}: {drawn} draws");
            }
        }
    }
}

/// What a list keeps of its image, as GetImageInfo's bitmaps show it:
/// comctl32 6's 32-bit image premultiplied (0x80402010 kept as
/// 0x80201008, alpha 0 all 0) whatever its mask; the masked pixels of an
/// image without alpha black; the mask.
#[test]
fn a_list_keeps_its_images_as_windows_does() {
    for (text, v6) in [(V6, true), (V5, false)] {
        for name in LISTS {
            let (flags, alpha, how) = made(name).unwrap();
            let mut bench = Bench::new(v6, 4);
            let bitmap = bench.image(alpha);
            let handle = bench.list_of(flags, bitmap, how);
            let image = bench.list(handle).images[0].clone();
            let row = |i: u32| (W + i) as usize;
            let measured = lines(text, name);
            let value = |label: &str| line(&measured, label).map(|(_, v)| v).filter(|v| v.len() == 8);
            let colours: Vec<u32> = match &image.alpha {
                Some(alpha) => (0..W).map(|i| alpha.pixels[row(i)]).collect(),
                None => (0..W).map(|i| image.pixels[row(i)].unwrap_or(0)).collect(),
            };
            let windows = value("info-image").unwrap();
            let keep = if image.alpha.is_some() { u32::MAX } else { 0xFF_FFFF };
            assert_eq!(colours, windows.iter().map(|v| v & keep).collect::<Vec<_>>(), "comctl32 {} {name}", if v6 { 6 } else { 5 });
            match value("info-mask") {
                Some(mask) => assert_eq!((0..W).map(|i| if image.hidden(row(i)) { 0xFF_FFFF } else { 0 }).collect::<Vec<_>>(), mask, "{name} mask"),
                None => assert_eq!(flags & 1, 0, "{name}: a mask"),
            }
        }
    }
}

/// ImageList_GetIcon of a comctl32 6 image kept by its alpha: the icon's
/// colour its own colours (rounded down: 0x80201008 is 0x803F1F0F) with
/// their alpha, its mask the list's (all 0 without ILC_MASK).
#[test]
fn get_icon_gives_an_alpha_images_own_colours_and_its_lists_mask() {
    for name in ["color32", "color32-mask"] {
        let (flags, alpha, how) = made(name).unwrap();
        let mut bench = Bench::new(true, 8);
        let bitmap = bench.image(alpha);
        let list = bench.list_of(flags, bitmap, how);
        let icon = bench.api("ImageList_GetIcon", &[list, 0, 0]);
        assert_ne!(icon, 0);
        let planes = user::icon_planes::icon_planes(&bench.ctx, icon).expect("planes");
        let measured = lines(V6, name);
        let row = |i: u32| (W + i) as usize;
        assert_eq!((0..W).map(|i| planes.image[row(i)]).collect::<Vec<_>>(), pixels_of(&measured, "geticon-colour"), "{name}");
        assert_eq!((0..W).map(|i| if planes.and[row(i)] { 0xFF_FFFF } else { 0 }).collect::<Vec<_>>(), pixels_of(&measured, "geticon-mask"), "{name}");
        assert!(planes.alpha);
    }
}

/// #2112: DrawIconEx(DI_NORMAL) of that icon over 0xF0F0F0 draws as
/// Windows does (il2105.c, geticon-drawiconex): its straight colours
/// premultiplied rounded down, plus what their alpha leaves of the
/// destination (0x803F1F0F: 0x97877F; 0x40BF7F3F: 0xE3D3C3), as the
/// planes say their colours are straight (75e17d370).
#[test]
fn draw_icon_ex_of_get_icons_icon_premultiplies_its_straight_colours() {
    for name in ["color32", "color32-mask"] {
        let (flags, alpha, how) = made(name).unwrap();
        let mut bench = Bench::new(true, 8);
        let bitmap = bench.image(alpha);
        let list = bench.list_of(flags, bitmap, how);
        let icon = bench.api("ImageList_GetIcon", &[list, 0, 0]);
        bench.fill();
        let dc = bench.dc;
        assert_eq!(bench.api("DrawIconEx", &[dc, 0, 0, icon, W, H, 0, 0, 3]), 1, "{name}");
        let colours = |row: Vec<u32>| row.into_iter().map(|v| v & 0xFF_FFFF).collect::<Vec<_>>();
        assert_eq!(colours(bench.pixels(1..2)), colours(pixels_of(&lines(V6, name), "geticon-drawiconex")), "{name}");
    }
}

/// ImageList_Write and ImageList_Read keep an image's alpha: the images'
/// bitmap has the kept (premultiplied) pixels as Windows' stream has them,
/// and the list read back draws as Windows' does.
#[test]
fn a_stream_keeps_an_alpha_image_as_windows_writes_it() {
    for (text, v6) in [(V6, true), (V5, false)] {
        for name in ["color32", "color32-mask", "color24", "color24-mask"] {
            let (flags, alpha, how) = made(name).unwrap();
            let mut bench = Bench::new(v6, 4);
            let bitmap = bench.image(alpha);
            let handle = bench.list_of(flags, bitmap, how);
            let version = if v6 { crate::win32::imagelist_stream::VERSION_NORMAL } else { crate::win32::imagelist_stream::VERSION_DOWNLEVEL };
            let ours = crate::win32::imagelist_stream::encode(&bench.list(handle), version).unwrap();
            let windows = stream_bytes(text, name);
            let (mut at, mut theirs_at) = (crate::win32::imagelist_stream::HEADER_SIZE, crate::win32::imagelist_stream::HEADER_SIZE);
            for bitmap in 0..(1 + (flags & 1)) {
                let ((our_row, next), (their_row, their_next)) = (bmp_row1(&ours, at), bmp_row1(&windows, theirs_at));
                // (comctl32 5 writes a 32-bit image's alpha as it was given;
                // OTW's comctl32 5 kept none.)
                let keep = if v6 || flags & 0xFE != 0x20 || bitmap == 1 { u32::MAX } else { 0xFF_FFFF };
                let mask = |row: Vec<u32>| row.into_iter().map(|v| v & keep).collect::<Vec<_>>();
                assert_eq!(mask(our_row), mask(their_row), "comctl32 {} {name} bitmap {bitmap}", if v6 { 6 } else { 5 });
                (at, theirs_at) = (next, their_next);
            }
            let back = crate::win32::imagelist_stream::decode(&mut {
                let mut rest = &ours[..];
                move |n: usize| {
                    let (now, later) = rest.split_at(n.min(rest.len()));
                    rest = later;
                    Some(now.to_vec())
                }
            })
            .unwrap();
            let read = add_image_list(&bench.ctx, &mut bench.memory, back);
            let (ok, otw) = bench.draw(read, "normal").unwrap();
            let measured = lines(text, name);
            assert_eq!((ok, otw), (number_of(&measured, "read-normal"), kept(v6, &pixels_of(&measured, "read-normal"))), "comctl32 {} {name} read back", if v6 { 6 } else { 5 });
        }
    }
}

/// Overlays, ImageList_Duplicate, Copy and Merge with comctl32 6: an
/// overlay needs ILC_MASK and is drawn over the image by its alpha; a
/// duplicate and a copy keep the alpha; a merge of the alpha image over an
/// opaque green one is opaque, blended (0x80402010 as 0x207008), with an
/// all-0 mask.
#[test]
fn overlays_duplicates_copies_and_merges_keep_the_alpha() {
    for ptr in [4, 8] {
        for (name, flags) in [("overlay-color32", 0x20), ("overlay-color32-mask", 0x21)] {
            let mut bench = Bench::new(true, ptr);
            let bitmap = bench.image(true);
            let list = bench.list_of(flags, bitmap, 0);
            let green = bench.section(&[0xFF00_C000; (W * H) as usize]);
            let m = lines(V6, name);
            assert_eq!(bench.api("ImageList_Add", &[list, green, 0]), number_of(&m, "add-green"));
            assert_eq!(bench.api("ImageList_SetOverlayImage", &[list, 0, 1]), number_of(&m, "setoverlay"), "{name}");
            let ok = bench.draw_ex(list, 1, CLR_DEFAULT, CLR_DEFAULT, 0x100);
            assert_eq!((ok, bench.pixels(1..2)), (1, pixels_of(&m, "green-overlay1")), "{name} overlay");
            let copy = bench.api("ImageList_Duplicate", &[list]);
            let ok = bench.draw_ex(copy, 0, CLR_DEFAULT, CLR_DEFAULT, 0);
            assert_eq!((ok, bench.pixels(1..2)), (1, pixels_of(&m, "duplicate")), "{name} duplicate");
            assert_eq!(bench.api("ImageList_Copy", &[copy, 1, copy, 0, 0]), number_of(&m, "copy"));
            let ok = bench.draw_ex(copy, 1, CLR_DEFAULT, CLR_DEFAULT, 0);
            assert_eq!((ok, bench.pixels(1..2)), (1, pixels_of(&m, "copied-to-1")), "{name} copied");
            let merged = bench.api("ImageList_Merge", &[list, 1, list, 0, 0, 0]);
            let ok = bench.draw_ex(merged, 0, CLR_DEFAULT, CLR_DEFAULT, 0);
            assert_eq!((ok, bench.pixels(1..2)), (1, pixels_of(&m, "merge-green-under")), "{name} merged");
            let image = bench.list(merged).images[0].clone();
            let kept: Vec<u32> = (0..W).map(|i| image.alpha.as_ref().unwrap().pixels[(W + i) as usize]).collect();
            assert_eq!(kept, pixels_of(&m, "merge-info-image"), "{name} merged image");
            assert!((0..W).all(|i| !image.hidden((W + i) as usize)), "{name}: the merge's mask all 0");
        }
    }
}

/// ImageList_ReplaceIcon of a program's icon with alpha (CreateIconIndirect
/// of the image, an all-0 mask): a 32-bit list keeps it premultiplied and
/// draws it by its alpha; a 24-bit one keeps it drawn over black.
#[test]
fn an_icon_with_alpha_is_kept_by_it() {
    for ptr in [4, 8] {
        for (name, flags) in [("icon-color32", 0x20), ("icon-color32-mask", 0x21), ("icon-color24-mask", 0x19)] {
            let mut bench = Bench::new(true, ptr);
            let colour = bench.image(true);
            let mask = bench.gdi("CreateBitmap", &[W, H, 1, 1, 0]);
            let info: Vec<u32> = if ptr == 8 { vec![1, 0, 0, 0, mask, 0, colour, 0] } else { vec![1, 0, 0, mask, colour] };
            bench.memory.write_bytes(ICONINFO, &info.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
            let icon = bench.call("USER32.dll", "CreateIconIndirect", &[ICONINFO]);
            assert_ne!(icon, 0);
            let list = bench.api("ImageList_Create", &[W, H, flags, 4, 4]);
            let m = lines(V6, name);
            assert_eq!(bench.api("ImageList_ReplaceIcon", &[list, u32::MAX, icon]), number_of(&m, "addicon"));
            let ok = bench.draw_ex(list, 0, CLR_DEFAULT, CLR_DEFAULT, 0);
            assert_eq!((ok, bench.pixels(1..2)), (1, pixels_of(&m, "icon-normal")), "{name} ({ptr}-byte pointers)");
            let image = bench.list(list).images[0].clone();
            let kept: Vec<u32> = match &image.alpha {
                Some(alpha) => (0..W).map(|i| alpha.pixels[(W + i) as usize]).collect(),
                None => (0..W).map(|i| image.pixels[(W + i) as usize].unwrap_or(0)).collect(),
            };
            assert_eq!(kept, pixels_of(&m, "icon-info-image"), "{name} kept");
        }
    }
}

/// ILD_BLEND25 and ILD_BLEND50 with each rgbFg, every pixel: comctl32 6's
/// 32-bit lists mix the highlight into the premultiplied colour (a
/// quarter or a half, in 256ths, down) where the alpha is over 0x80, and
/// draw at a quarter's or half's opacity with another colour (CLR_NONE:
/// half, not where the mask is 1); the lists of fewer bits, and comctl32
/// 5's, dither: every other pixel the colour (comctl32 6's ILD_BLEND25
/// every other of every other row, 5's as its ILD_BLEND50), CLR_NONE black
/// or, with a mask, see-through.
#[test]
fn blends_are_as_windows_draws_them() {
    for (text, v6) in [(V6_BLEND, true), (V5_BLEND, false)] {
        for (name, flags, how) in [("ramp-color32", 0x20, 0), ("opaque-color24", 0x18, 0), ("opaque-color32", 0x20, 0), ("opaque-color24-mask", 0x19, 1), ("alpha-color32-mask", 0x21, 1)] {
            let mut bench = Bench::new(v6, 4);
            let bitmap = match name {
                "ramp-color32" => {
                    let pixels: Vec<u32> = (0..32).map(|i| u32::from(RAMP[i]) << 24 | if i >= 25 { 0x80_8080 } else { 0 }).collect();
                    bench.section(&pixels)
                }
                "alpha-color32-mask" => bench.image(true),
                _ => bench.image(false),
            };
            let list = bench.list_of(flags, bitmap, how);
            let cases = blend_lines(text, name);
            assert_eq!(cases.len(), 8, "{name}");
            for (label, windows) in cases {
                let (fg, style) = match label {
                    "normal" => (CLR_DEFAULT, 0),
                    "blend25" => (CLR_DEFAULT, 2),
                    "blend50" => (CLR_DEFAULT, 4),
                    "blend25-fg-blue" => (0x00FF_0000, 2),
                    "blend25-fg-none" => (CLR_NONE, 2),
                    "blend50-fg-blue" => (0x00FF_0000, 4),
                    "blend50-fg-none" => (CLR_NONE, 4),
                    "blend50-transparent" => (CLR_DEFAULT, 5),
                    other => panic!("{other}"),
                };
                assert_eq!(bench.draw_ex(list, 0, CLR_DEFAULT, fg, style), 1);
                assert_eq!(bench.pixels(0..4), kept(v6, &windows), "comctl32 {} {name} {label}", if v6 { 6 } else { 5 });
            }
        }
    }
}

/// The pixel arithmetic alone: premultiplied rounded, its own colour
/// rounded down, drawn over a colour.
#[test]
fn premultiplying_and_blending_round_as_windows() {
    use super::list_image::{over, premultiplied, unpremultiplied};
    assert_eq!(premultiplied(0x8040_2010), 0x8020_1008);
    assert_eq!(premultiplied(0x7F20_4080), 0x7F10_2040);
    assert_eq!(premultiplied(0x01FF_FFFF), 0x0101_0101);
    assert_eq!(premultiplied(0x00FF_00FF), 0);
    assert_eq!(unpremultiplied(0x8020_1008), 0x803F_1F0F);
    assert_eq!(unpremultiplied(0x4030_2010), 0x40BF_7F3F);
    assert_eq!(over(0x20_1008, 0x80, 0xF0_F0F0), 0x98_8880);
    assert_eq!(over(0x20_1008, 0x80, 0xFF_0000), 0x9F_1008);
    assert_eq!(over(0x10_2030, 0xFE, 0xF0_F0F0), 0x11_2131);
}
