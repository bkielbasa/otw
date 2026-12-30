//! The paths `scripts/windows-oracle/outline2954.cpp` outlined, outlined
//! here and compared point by point with what Windows printed
//! (`testdata/outline2954-windows.txt`, run 52655473884), and the flat
//! API's function in both widths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::geom::{Matrix, Path, RectF, IDENTITY};
use super::*;
use crate::win32::nt6::testing::{x64, x86};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/outline2954-windows.txt");

/// A case of the file: its fill mode and its points with their types.
fn windows(case: &str) -> (u32, Vec<(f32, f32, u8)>) {
    let mut lines = WINDOWS.lines().skip_while(|line| !line.starts_with(&format!("{case}: ")));
    let head = lines.next().unwrap_or_else(|| panic!("no case {case}"));
    assert!(head.contains(": status 0 fill "), "{head}");
    let fill = head.split(" fill ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
    let points = lines
        .take_while(|line| line.starts_with("  "))
        .map(|line| {
            let mut words = line.split_whitespace();
            let x = words.next().unwrap().parse().unwrap();
            let y = words.next().unwrap().parse().unwrap();
            (x, y, u8::from_str_radix(words.nth(1).unwrap(), 16).unwrap())
        })
        .collect();
    (fill, points)
}

fn rectangles(winding: bool, list: &[(f32, f32, f32, f32)]) -> Path {
    let mut path = Path::new(winding);
    for &(x, y, w, h) in list {
        path.add_rectangle(RectF::new(x, y, w, h));
    }
    path
}

/// The path outlined is what Windows made of it: the same points with
/// the same types, in its order.
fn check(case: &str, path: &Path, matrix: &Matrix) {
    let ours = outlined(path, matrix, 0.2);
    let (fill, points) = windows(case);
    assert_eq!(u32::from(ours.winding), fill, "{case}: the fill mode");
    assert_eq!(ours.points.len(), points.len(), "{case}: {:?}", ours.points);
    for (i, &(x, y, kind)) in points.iter().enumerate() {
        let (ox, oy) = ours.points[i];
        assert!((ox - x).abs() < 0.001 && (oy - y).abs() < 0.001, "{case}: point {i} is {ox} {oy}, on Windows {x} {y}");
        assert_eq!(ours.types[i], kind, "{case}: point {i}'s type");
    }
}

const STACKED: [(f32, f32, f32, f32); 2] = [(0.0, 0.0, 100.0, 20.0), (0.0, 20.0, 80.0, 20.0)];
const CORNER: [(f32, f32, f32, f32); 2] = [(0.0, 0.0, 100.0, 100.0), (50.0, 50.0, 100.0, 100.0)];
const NESTED: [(f32, f32, f32, f32); 2] = [(0.0, 0.0, 100.0, 100.0), (25.0, 25.0, 50.0, 50.0)];

#[test]
fn one_figure_stays_and_figures_apart_stay_apart() {
    check("one rectangle", &rectangles(true, &[(10.0, 20.0, 100.0, 50.0)]), &IDENTITY);
    check("two apart", &rectangles(true, &[(0.0, 0.0, 10.0, 10.0), (20.0, 0.0, 10.0, 10.0)]), &IDENTITY);
}

#[test]
fn figures_that_touch_along_an_edge_stay_apart_with_the_other_s_corner_in_the_edge() {
    // (The lines of a text selection in SumatraPDF.)
    check("two stacked, touching", &rectangles(true, &STACKED), &IDENTITY);
    check("three lines, touching", &rectangles(true, &[(0.0, 0.0, 200.0, 16.0), (0.0, 16.0, 150.0, 16.0), (0.0, 32.0, 180.0, 16.0)]), &IDENTITY);
    check("two stacked, flatness 0", &rectangles(true, &STACKED), &IDENTITY);
}

#[test]
fn figures_that_overlap_become_one_around_both() {
    check("two lines, overlapping", &rectangles(true, &[(0.0, 0.0, 200.0, 18.0), (0.0, 16.0, 150.0, 18.0)]), &IDENTITY);
    check("two overlapping at a corner", &rectangles(true, &CORNER), &IDENTITY);
    let mut path = Path::new(true);
    path.add_polygon(&[(0.0, 0.0), (100.0, 0.0), (50.0, 80.0)]);
    path.add_rectangle(RectF::new(40.0, 20.0, 100.0, 20.0));
    check("a triangle and a rectangle across it", &path, &IDENTITY);
}

#[test]
fn the_alternate_mode_is_outlined_as_the_winding_mode_and_the_result_is_alternate() {
    check("two overlapping at a corner, alternate", &rectangles(false, &CORNER), &IDENTITY);
    check("nested, alternate", &rectangles(false, &NESTED), &IDENTITY);
}

#[test]
fn a_figure_inside_another_goes_unless_it_runs_the_other_way_and_a_copy_is_one() {
    check("nested", &rectangles(true, &NESTED), &IDENTITY);
    check("the same twice", &rectangles(true, &[(0.0, 0.0, 10.0, 10.0), (0.0, 0.0, 10.0, 10.0)]), &IDENTITY);
    let mut path = rectangles(true, &[(0.0, 0.0, 100.0, 100.0)]);
    path.add_polygon(&[(25.0, 25.0), (25.0, 75.0), (75.0, 75.0), (75.0, 25.0)]);
    check("a hole", &path, &IDENTITY);
}

#[test]
fn the_matrix_moves_the_points_and_an_open_figure_is_closed() {
    check("two stacked, matrix 2 2 +5 +7", &rectangles(true, &STACKED), &Matrix::scale(2.0, 2.0).then(&Matrix::translate(5.0, 7.0)));
    let mut path = Path::new(true);
    path.new_figure = true;
    path.add_lines(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)]);
    check("an open figure of two lines", &path, &IDENTITY);
}

#[test]
fn an_empty_path_stays_as_it_is_and_curves_become_lines() {
    let (fill, points) = windows("empty");
    let empty = outlined(&Path::new(true), &IDENTITY, 0.2);
    assert_eq!((u32::from(empty.winding), empty.points.len()), (fill, points.len()));
    // An ellipse: lines only, within the same bounds (Windows made 52
    // points of it; how many is the flattening's own).
    let mut path = Path::new(true);
    path.add_ellipse(RectF::new(0.0, 0.0, 100.0, 50.0));
    let ours = outlined(&path, &IDENTITY, 0.2);
    assert!(WINDOWS.contains("an ellipse: status 0 fill 0 count 52 beziers 0 bounds 0.000 0.000 100.000 50.000"));
    assert!(!ours.winding && ours.points.len() > 20, "{}", ours.points.len());
    assert!(ours.types[1..].iter().all(|kind| kind & 7 == 1));
    let bounds = ours.bounds(&IDENTITY);
    assert!(bounds.x.abs() < 0.01 && bounds.y.abs() < 0.01 && (bounds.w - 100.0).abs() < 0.01 && (bounds.h - 50.0).abs() < 0.01, "{bounds:?}");
}

#[test]
fn a_path_of_very_many_lines_keeps_its_figures_to_be_filled_by_winding() {
    let mut path = Path::new(false);
    for i in 0..1100 {
        path.add_rectangle(RectF::new(i as f32, 0.0, 2.0, 2.0));
    }
    let ours = outlined(&path, &IDENTITY, 0.2);
    assert!(ours.winding);
    assert_eq!(ours.points.len(), 4400);
}

#[test]
fn the_flat_api_outlines_a_path_for_32_and_64_bit_programs() {
    let f = |v: f32| v.to_bits();
    for wide in [false, true] {
        let (ctx, mut m) = if wide { x64() } else { x86() };
        let call = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
            if wide {
                let wide_args: Vec<u64> = args.iter().map(|&a| a.into()).collect();
                let done = super::super::call(&ctx, m, name, &wide_args).unwrap_or_else(|| panic!("{name} is not offered"));
                done.wide.unwrap_or(done.value.into()) as u32
            } else {
                super::super::dispatch(&ctx, m, name, args).unwrap_or_else(|| panic!("{name} is not offered")).value
            }
        };
        assert_eq!(call(&mut m, "GdipCreatePath", &[1, 0x1000]), 0);
        let path = m.read_u32(0x1000).unwrap();
        for (x, y, w, h) in CORNER {
            // (Whole numbers: a 64-bit program's REALs come in registers.)
            assert_eq!(call(&mut m, "GdipAddPathRectangleI", &[path, x as u32, y as u32, w as u32, h as u32]), 0);
        }
        assert_eq!(call(&mut m, "GdipWindingModeOutline", &[path, 0, f(0.2)]), 0, "64-bit: {wide}");
        assert_eq!(call(&mut m, "GdipGetPointCount", &[path, 0x1010]), 0);
        assert_eq!(m.read_u32(0x1010), Some(8), "64-bit: {wide}");
        assert_eq!(call(&mut m, "GdipGetPathFillMode", &[path, 0x1010]), 0);
        assert_eq!(m.read_u32(0x1010), Some(0));
    }
}
