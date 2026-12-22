//! ScriptShapeOpenType and ScriptPlaceOpenType beside ScriptShape and
//! ScriptPlace (#1444, #1456), replayed from what usp1289.exe 1444 and
//! 1456 printed on Windows Server 2025 (run 51176336529; Server 2022 the
//! same line for line but for the eScripts past its last, 218 to 224).
//!
//! `testdata/usp1444-windows.txt`: Arial, Times New Roman, Segoe UI and
//! MS Sans Serif at -16, a spread of strings; each item of
//! ScriptItemizeOpenType (`item` lines: its tag and eScript) with an `s`
//! line (ScriptShape, ScriptPlace) and four `o` lines (the OpenType pair
//! with tag 0, the item's own, a wrong one, `arab` or `latn` on an Arabic
//! item, and `DFLT`); then `e` lines, a bare SCRIPT_ANALYSIS of each
//! eScript on "a" in Arial with tag 0 (`o0`) and `latn` (`ol`).
//! `testdata/usp1456-windows.txt`: the nine bitmap faces of #1442 at
//! lfHeight 0, -12 and -18, round 1442's sixteen characters, U+4E00,
//! U+0001, "A\u{2022}\u{e9}" and "Hello, World", each item with its own
//! tag, 0 and `latn`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::gdi_support::*;
use super::raster_props_tests::font_dc;
use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS_1444: &str = include_str!("testdata/usp1444-windows.txt");
const WINDOWS_1456: &str = include_str!("testdata/usp1456-windows.txt");

/// One call pair's answer: shaping's HRESULT, glyphs, clusters, visual
/// attributes (the SCRIPT_GLYPHPROPs' for the OpenType pair) and
/// SCRIPT_CHARPROPs (none for ScriptShape); placing's HRESULT, advances,
/// offsets and ABC.
#[derive(Debug, Clone, PartialEq, Default)]
struct Out {
    shape: u32,
    glyphs: Vec<u16>,
    clusters: Vec<u16>,
    visattrs: Vec<u16>,
    props: Vec<u16>,
    place: u32,
    adv: Vec<i32>,
    off: Vec<(i32, i32)>,
    abc: [i32; 3],
}

impl Out {
    /// The shaping and placing, without the HRESULTs and char props.
    fn run(&self) -> (&[u16], &[u16], &[u16], &[i32], &[(i32, i32)], [i32; 3]) {
        (&self.glyphs, &self.clusters, &self.visattrs, &self.adv, &self.off, self.abc)
    }
}

#[derive(Debug)]
struct Item {
    at: usize,
    len: usize,
    tag: u32,
    plain: Out,
    open: Vec<(u32, Out)>,
}

#[derive(Debug)]
struct Run {
    face: String,
    height: i32,
    text: Vec<u16>,
    items: Vec<Item>,
}

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap()
}

/// An `s` or `o` line's numbers from its `shape` word on.
fn out(w: &[&str]) -> Out {
    let at = |key: &str| w.iter().position(|&x| x == key);
    let mut o = Out { shape: hex(w[at("shape").unwrap() + 1]), ..Default::default() };
    if o.shape != S_OK {
        return o;
    }
    let n: usize = w[at("n").unwrap() + 1].parse().unwrap();
    let words = |key: &str, count: usize, radix: u32| -> Vec<u16> { at(key).map_or_else(Vec::new, |k| w[k + 1..k + 1 + count].iter().map(|x| u16::from_str_radix(x, radix).unwrap()).collect()) };
    o.glyphs = words("g", n, 10);
    let c = at("c").unwrap();
    let chars = at("v").or(at("cp")).unwrap() - c - 1;
    o.clusters = words("c", chars, 10);
    o.visattrs = if at("v").is_some() { words("v", n, 16) } else { words("gp", n, 16) };
    o.props = words("cp", chars, 16);
    o.place = hex(w[at("place").unwrap() + 1]);
    if o.place == S_OK {
        let (adv, off, abc) = (at("adv").unwrap(), at("off").unwrap(), at("abc").unwrap());
        o.adv = w[adv + 1..off].iter().map(|x| x.parse().unwrap()).collect();
        o.off = w[off + 1..abc]
            .iter()
            .map(|x| {
                let (u, v) = x.split_once(',').unwrap();
                (u.parse().unwrap(), v.parse().unwrap())
            })
            .collect();
        // B is printed unsigned.
        o.abc = [w[abc + 1].parse().unwrap(), w[abc + 2].parse::<i64>().unwrap() as i32, w[abc + 3].parse().unwrap()];
    }
    o
}

fn runs(lines: &str) -> Vec<Run> {
    let mut all: Vec<Run> = Vec::new();
    let (mut face, mut height) = (String::new(), 0);
    for line in lines.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w[0] {
            "font" => {
                let quoted: Vec<&str> = line.split('"').collect();
                face = quoted[1].to_string();
                height = quoted[2].split_whitespace().nth(1).unwrap().parse().unwrap();
            }
            "str" => all.push(Run { face: face.clone(), height, text: w[1].split(',').map(|x| hex(x) as u16).collect(), items: Vec::new() }),
            "item" => all.last_mut().unwrap().items.push(Item { at: w[3].parse().unwrap(), len: w[5].parse().unwrap(), tag: hex(w[7]), plain: Out::default(), open: Vec::new() }),
            "s" => all.last_mut().unwrap().items.last_mut().unwrap().plain = out(&w),
            "o" => all.last_mut().unwrap().items.last_mut().unwrap().open.push((hex(w[1]), out(&w))),
            "e" => {}
            _ => panic!("{line}"),
        }
    }
    all
}

/// OTW's ScriptItemizeOpenType of the text at 0x1000: (position, length,
/// tag) of each item, the items at 0x3000.
fn our_items(ctx: &ApiContext, memory: &mut Sparse, len: u32) -> Vec<(usize, usize, u32)> {
    assert_eq!(usp(ctx, memory, "ScriptItemizeOpenType", &[0x1000, len, 32, 0, 0, 0x3000, 0x3200, 0x3300]), S_OK);
    let n = memory.read_u32(0x3300).unwrap();
    (0..n).map(|k| {
        let at = memory.read_u32(0x3000 + 8 * k).unwrap();
        let end = memory.read_u32(0x3000 + 8 * (k + 1)).unwrap();
        (at as usize, (end - at) as usize, memory.read_u32(0x3200 + 4 * k).unwrap())
    })
    .collect()
}

/// OTW's ScriptShape and ScriptPlace (`tag` None) or ScriptShapeOpenType
/// and ScriptPlaceOpenType with `tag` of `len` characters at `chars`, the
/// item's SCRIPT_ANALYSIS at `psa`, a fresh cache.
fn our_calls(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, psa: u32, chars: u32, len: u32, tag: Option<u32>) -> Out {
    let _ = memory.write_u32(0x2200, 0);
    let mut o = Out::default();
    let n = match tag {
        None => {
            o.shape = usp(ctx, memory, "ScriptShape", &[hdc, 0x2200, chars, len, 64, psa, 0x4000, 0x4100, 0x4300, 0x4400]);
            let n = memory.read_u32(0x4400).unwrap();
            if o.shape == S_OK {
                o.visattrs = u16s(memory, 0x4300, n as usize);
                o.place = usp(ctx, memory, "ScriptPlace", &[hdc, 0x2200, 0x4000, n, 0x4300, psa, 0x4500, 0x4600, 0x4800]);
            }
            n
        }
        Some(tag) => {
            o.shape = usp(ctx, memory, "ScriptShapeOpenType", &[hdc, 0x2200, psa, tag, 0, 0, 0, 0, chars, len, 64, 0x4100, 0x4200, 0x4000, 0x4300, 0x4400]);
            let n = memory.read_u32(0x4400).unwrap();
            if o.shape == S_OK {
                o.visattrs = u16s(memory, 0x4300, 2 * n as usize).iter().step_by(2).copied().collect();
                o.props = u16s(memory, 0x4200, len as usize);
                o.place = usp(ctx, memory, "ScriptPlaceOpenType", &[hdc, 0x2200, psa, tag, 0, 0, 0, 0, chars, 0x4100, 0x4200, len, 0x4000, 0x4300, n, 0x4500, 0x4600, 0x4800]);
            }
            n
        }
    };
    if o.shape == S_OK {
        o.glyphs = u16s(memory, 0x4000, n as usize);
        o.clusters = u16s(memory, 0x4100, len as usize);
        if o.place == S_OK {
            o.adv = i32s(memory, 0x4500, n as usize);
            o.off = i32s(memory, 0x4600, 2 * n as usize).chunks(2).map(|p| (p[0], p[1])).collect();
            let abc = i32s(memory, 0x4800, 3);
            o.abc = [abc[0], abc[1], abc[2]];
        }
    }
    assert_eq!(usp(ctx, memory, "ScriptFreeCache", &[0x2200]), S_OK);
    o
}

const LATN: u32 = u32::from_le_bytes(*b"latn");

/// Windows' rule over every eScript: an analysis takes a tag of 0 only
/// where it takes `latn` too (the scripts whose own tag is 0 take any),
/// and every item the `item` lines tag 0 is of an eScript taking 0, every
/// one tagged `latn` of one taking `latn` alone.
#[test]
fn a_tag_of_zero_is_taken_by_exactly_the_scripts_tagged_zero() {
    let mut takes = std::collections::BTreeMap::new();
    for line in WINDOWS_1444.lines().filter(|l| l.starts_with("e ")) {
        let w: Vec<&str> = line.split_whitespace().collect();
        // ScriptShapeOpenType's HRESULTs (ScriptPlaceOpenType's after a
        // refused shaping are of glyphs never made).
        let (zero, latn) = (hex(w[6]) == S_OK, hex(w[9]) == S_OK);
        assert!(!zero || latn, "{line}");
        takes.insert(w[1].parse::<u32>().unwrap(), (zero, latn));
    }
    assert_eq!(takes.len(), 225);
    let zero: Vec<u32> = takes.iter().filter(|t| t.1 .0).map(|t| *t.0).collect();
    let latn: Vec<u32> = takes.iter().filter(|t| t.1 == &(false, true)).map(|t| *t.0).collect();
    assert_eq!((zero, latn), (vec![0, 1, 2, 4, 6, 12, 13, 23, 73, 147, 148], vec![3, 5, 11, 88, 195]));
    for line in WINDOWS_1444.lines().filter(|l| l.starts_with("item ")) {
        let w: Vec<&str> = line.split_whitespace().collect();
        let (tag, script) = (hex(w[7]), w[9].parse::<u32>().unwrap());
        match tag {
            0 => assert_eq!(takes[&script], (true, true), "{line}"),
            LATN => assert_eq!(takes[&script], (false, true), "{line}"),
            _ => assert_eq!(takes[&script], (false, false), "{line}"),
        }
    }
}

/// Each measured item on OTW: the OpenType pair takes the tags Windows
/// takes (any tag for an item tagged 0, its own alone otherwise) and,
/// where Windows gives ScriptShape's and ScriptPlace's results, gives
/// OTW's ScriptShape's and ScriptPlace's, and the space's fCanGlyphAlone.
#[test]
fn the_open_type_pair_takes_the_tags_windows_takes() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let (mut calls, mut taken, mut same, mut other_items) = (0, 0, 0, 0);
    for run in runs(WINDOWS_1444) {
        if crate::win32::fonts::db().family_index(&run.face).is_none() && run.face != "MS Sans Serif" {
            continue;
        }
        let hdc = font_dc(&ctx, &mut memory, &run.face, run.height);
        let len = put(&mut memory, 0x1000, &String::from_utf16(&run.text).unwrap());
        let ours = our_items(&ctx, &mut memory, len);
        for (k, item) in run.items.iter().enumerate() {
            let what = format!("{} {:04x?} item {k}", run.face, run.text);
            if ours.get(k) != Some(&(item.at, item.len, item.tag)) {
                other_items += 1;
                continue;
            }
            let (psa, chars) = (0x3004 + 8 * k as u32, 0x1000 + 2 * item.at as u32);
            let plain = our_calls(&ctx, &mut memory, hdc, psa, chars, item.len as u32, None);
            for (tag, windows) in &item.open {
                let mine = our_calls(&ctx, &mut memory, hdc, psa, chars, item.len as u32, Some(*tag));
                calls += 1;
                if windows.shape == shaping::USP_E_SCRIPT_NOT_IN_FONT || mine.shape == shaping::USP_E_SCRIPT_NOT_IN_FONT {
                    // The font, not the tag: Windows' fonts are not OTW's.
                    continue;
                }
                assert_eq!(mine.shape == E_INVALIDARG, windows.shape == E_INVALIDARG, "{what} tag {tag:08x}");
                if windows.shape != S_OK {
                    continue;
                }
                taken += 1;
                assert_eq!(mine.place, S_OK, "{what} tag {tag:08x}");
                assert_eq!(mine.props, windows.props, "{what} tag {tag:08x}: SCRIPT_CHARPROPs");
                if windows.run() == item.plain.run() {
                    same += 1;
                    assert_eq!(mine.run(), plain.run(), "{what} tag {tag:08x}");
                }
            }
        }
    }
    // (calls; taken by Windows; of those, ScriptShape's and ScriptPlace's
    // results on Windows: all but `arab` and `DFLT` on U+0301 U+0300,
    // whose second mark Windows then leaves unraised; items OTW makes
    // otherwise).
    assert_eq!((calls, taken, same, other_items), (608, 299, 293, 0));
}

/// Windows' bitmap-face lines: the OpenType pair with the item's own tag
/// is ScriptShape and ScriptPlace in every item, and takes 0 only for
/// the items tagged 0 (control characters).
#[test]
fn on_a_bitmap_face_windows_open_type_pair_is_scriptshape_and_scriptplace() {
    let all = runs(WINDOWS_1456);
    assert_eq!(all.len(), 9 * 3 * 20);
    let mut items = 0;
    for run in &all {
        for item in &run.items {
            items += 1;
            assert_eq!(item.open.iter().map(|o| o.0).collect::<Vec<u32>>(), [item.tag, 0, LATN]);
            let own = &item.open[0].1;
            assert_eq!((own.shape, own.run()), (item.plain.shape, item.plain.run()), "{} {:04x?}", run.face, run.text);
            assert_eq!(item.open[1].1.shape == S_OK, item.tag == 0, "{} {:04x?}", run.face, run.text);
            assert_eq!(item.open[2].1.shape == S_OK, item.tag == 0 || item.tag == LATN, "{} {:04x?}", run.face, run.text);
        }
    }
    assert_eq!(items, 648);
}

/// OTW's OpenType pair on the bitmap faces: the bytes of #1442 (U+2022
/// 149), Windows' glyphs, clusters and char props, and OTW's ScriptShape
/// and ScriptPlace in every item; the tags Windows takes. (OTW's bitmap
/// faces are not Windows' (#1395): the advances are compared with OTW's
/// ScriptPlace, which Windows' lines say they are.)
#[test]
fn on_a_bitmap_face_the_open_type_pair_gives_the_faces_bytes() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let (mut calls, mut taken, mut visattrs_windows, mut other_items) = (0, 0, 0, 0);
    for run in runs(WINDOWS_1456) {
        let hdc = font_dc(&ctx, &mut memory, &run.face, run.height);
        let len = put(&mut memory, 0x1000, &String::from_utf16(&run.text).unwrap());
        let ours = our_items(&ctx, &mut memory, len);
        for (k, item) in run.items.iter().enumerate() {
            let what = format!("{} {} {:04x?} item {k}", run.face, run.height, run.text);
            if ours.get(k) != Some(&(item.at, item.len, item.tag)) {
                // U+FFFD: Windows tags its item `latn`, OTW 0.
                other_items += 1;
                continue;
            }
            let (psa, chars) = (0x3004 + 8 * k as u32, 0x1000 + 2 * item.at as u32);
            let plain = our_calls(&ctx, &mut memory, hdc, psa, chars, item.len as u32, None);
            for (tag, windows) in &item.open {
                let mine = our_calls(&ctx, &mut memory, hdc, psa, chars, item.len as u32, Some(*tag));
                calls += 1;
                assert_eq!(mine.shape, windows.shape, "{what} tag {tag:08x}");
                if windows.shape != S_OK {
                    continue;
                }
                assert_eq!(mine.run(), plain.run(), "{what} tag {tag:08x}");
                // Windows' visual attributes have fShapeReserved's low bit
                // (0x100) set, ScriptShape's too; OTW leaves it clear.
                let visattrs: Vec<u16> = windows.visattrs.iter().map(|v| v & 0xFF).collect();
                assert_eq!((&mine.clusters, &mine.props), (&windows.clusters, &windows.props), "{what} tag {tag:08x}");
                assert_eq!(mine.glyphs, windows.glyphs, "{what} tag {tag:08x}");
                // Not yet: a control character's (U+0001, U+0007, U+007F
                // 0x14, U+0081 and U+008D 0x54 outside Terminal), which is
                // ScriptShape's too; OTW's 0x12.
                visattrs_windows += usize::from(mine.visattrs == visattrs);
                taken += 1;
            }
        }
    }
    assert_eq!((calls, taken, visattrs_windows, other_items), (1863, 1350, 945, 27));
}
