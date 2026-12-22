//! Thin and null pens' shapes by graphics mode and by whether the DC's
//! world transform was ever set, against Windows (#1197): the
//! scripts/windows-oracle/thin1197.c probe (testdata/thin1197-windows.txt,
//! notes thin1197.md), Ellipse, Arc, Chord, Pie, RoundRect and Rectangle
//! of one box with a cosmetic, a 1-wide geometric, a PS_INSIDEFRAME and
//! the null pen, with and without a brush, pixel by pixel.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const THIN: &str = include_str!("../../testdata/thin1197-windows.txt");

/// One case: its head's fields (setup, mode, shape, pen, fill) and
/// Windows' pen and brush pixels.
struct Thin {
    head: String,
    setup: String,
    shape: String,
    pen: String,
    filled: bool,
    pen_pixels: Pixels,
    brush_pixels: Pixels,
}

fn thin_cases() -> Vec<Thin> {
    let mut out: Vec<Thin> = Vec::new();
    for l in THIN.lines() {
        if let Some(head) = l.strip_prefix("thin1197 ") {
            let f: Vec<&str> = head.split_whitespace().collect();
            out.push(Thin {
                head: head.to_string(),
                setup: f[0].to_string(),
                shape: f[3].to_string(),
                pen: f[4].to_string(),
                filled: f[5] == "filled",
                pen_pixels: Pixels::new(),
                brush_pixels: Pixels::new(),
            });
        } else if let Some(rest) = l.trim_start().strip_prefix("pen ") {
            out.last_mut().unwrap().pen_pixels = runs(rest);
        } else if let Some(rest) = l.trim_start().strip_prefix("brush ") {
            out.last_mut().unwrap().brush_pixels = runs(rest);
        }
    }
    out
}

/// The probe's setup on a fresh DC.
fn set_up(dc: &mut Dc, setup: &str) {
    let hdc = dc.hdc;
    let xform = |dc: &mut Dc, x: [f32; 6]| {
        for (i, v) in x.iter().enumerate() {
            dc.m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
        }
        assert_eq!(dc.call("SetWorldTransform", &[hdc, 0x2800]), 1);
    };
    const ID: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    const MOVE: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 3.0, 2.0];
    const MIRROR: [f32; 6] = [-1.0, 0.0, 0.0, 1.0, 63.0, 0.0];
    if setup == "fresh" {
        return;
    }
    dc.call("SetGraphicsMode", &[hdc, 2]);
    match setup {
        "adv" | "back-adv" => {}
        "adv-id" | "back-id" => xform(dc, ID),
        "adv-move" => xform(dc, MOVE),
        "adv-scale2" => xform(dc, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
        "adv-mirror" => xform(dc, MIRROR),
        "adv-mwt-identity" | "back-scaled" => {
            for (i, v) in [1.5f32, 0.0, 0.0, 1.5, 0.0, 0.0].iter().enumerate() {
                dc.m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
            }
            assert_eq!(dc.call("ModifyWorldTransform", &[hdc, 0x2800, 2]), 1);
            assert_eq!(dc.call("ModifyWorldTransform", &[hdc, 0, 1]), 1);
        }
        "back-moved" => {
            xform(dc, MOVE);
            xform(dc, ID);
        }
        "back-mirror" => {
            xform(dc, MIRROR);
            xform(dc, ID);
        }
        other => panic!("setup {other}"),
    }
    if setup.starts_with("back-") {
        dc.call("SetGraphicsMode", &[hdc, 1]);
    }
}

/// What OTW paints for a case: (pen, brush).
fn draw(c: &Thin) -> (Pixels, Pixels) {
    let mut dc = Dc::canvas();
    let hdc = dc.hdc;
    set_up(&mut dc, &c.setup);
    // ExtCreatePen's LOGBRUSH: solid black.
    for i in 0..3 {
        dc.m.write_u32(0x2000 + i * 4, 0);
    }
    let pen = match c.pen.as_str() {
        "cosmetic" => dc.call("CreatePen", &[0, 0, 0]),
        // PS_GEOMETRIC | PS_SOLID, round caps and joins.
        "geo1" => dc.call("ExtCreatePen", &[0x10000, 1, 0x2000, 0, 0]),
        "inside1" => dc.call("CreatePen", &[6, 1, 0]),
        "null" => dc.call("GetStockObject", &[8]),
        other => panic!("pen {other}"),
    };
    dc.call("SelectObject", &[hdc, pen]);
    dc.brush(c.filled.then_some(0x80_8080));
    let a = |v: &[i32]| v.iter().map(|&x| x as u32).collect::<Vec<u32>>();
    let (name, args) = match c.shape.as_str() {
        "ellipse" => ("Ellipse", a(&[6, 7, 26, 22])),
        "arc" => ("Arc", a(&[6, 7, 26, 22, 16, 40, 0, 14])),
        "chord" => ("Chord", a(&[6, 7, 26, 22, 16, 40, 0, 14])),
        "pie" => ("Pie", a(&[6, 7, 26, 22, 16, 40, 0, 14])),
        "roundrect" => ("RoundRect", a(&[6, 7, 26, 22, 8, 6])),
        "rectangle" => ("Rectangle", a(&[6, 7, 26, 22])),
        other => panic!("shape {other}"),
    };
    let mut call = vec![hdc];
    call.extend(args);
    dc.call(name, &call);
    dc.pixels()
}

/// Every case's pen and brush pixels are Windows': the one-pixel pens'
/// Ellipse, Arc, Chord, Pie and RoundRect are the line through the
/// call's path (whose box keeps its right and bottom edges in
/// GM_ADVANCED and on a DC whose world transform was once set, #1197),
/// over the brush's fill of it, and Rectangle keeps its edges in
/// GM_ADVANCED only. The null pen's brush fills the path the call makes
/// with the null pen, of a box of its own (#1349). Not yet: under the
/// mirroring transform the null pen's Chord and Pie fill one pixel more
/// than Windows, (38,11), their arc's control points being a sixteenth
/// off there with any pen (#1350).
#[test]
fn thin_shapes_by_graphics_mode_and_world_transform_are_windows_pixels() {
    let cases = thin_cases();
    assert_eq!(cases.len(), 12 * (5 * 7 + 3));
    let mut differ: BTreeMap<String, u32> = BTreeMap::new();
    for c in &cases {
        let (pen, brush) = draw(c);
        if pen != c.pen_pixels || brush != c.brush_pixels {
            eprintln!("differs: {} pen {}/{} brush {}/{}", c.head, pen.len(), c.pen_pixels.len(), brush.len(), c.brush_pixels.len());
            *differ.entry(format!("{} {} {}", c.setup, c.pen, c.shape)).or_default() += 1;
        }
    }
    let expected: BTreeMap<String, u32> = ["chord", "pie"].iter().map(|s| (format!("adv-mirror null {s}"), 1)).collect();
    assert_eq!(differ, expected);
}
