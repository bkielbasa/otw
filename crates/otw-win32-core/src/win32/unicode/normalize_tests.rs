//! The normalization forms against lines of Unicode's NormalizationTest.txt
//! and against what Windows made of every code point (#2572).

use super::*;

const LINES: &str = include_str!("testdata/normalization.txt");
/// "hash FORM PLANE VALUE": FNV-1a over what `norm2572 map` got for every
/// code point of a plane.
const ANSWERS: &str = include_str!("../testdata/norm2572-windows.txt");

fn form(number: u32) -> Form {
    Form::from_number(number).unwrap()
}

fn text(column: &str) -> Vec<u16> {
    column.split_whitespace().flat_map(|code| {
        let code = char::from_u32(u32::from_str_radix(code, 16).unwrap()).unwrap();
        code.encode_utf16(&mut [0; 2]).to_vec()
    }).collect()
}

fn normalized(number: u32, source: &[u16]) -> Vec<u16> {
    let (out, failure) = normalize_into(form(number), source, usize::MAX);
    assert_eq!(failure, None, "{source:X?}");
    out
}

#[test]
fn the_unicode_normalization_test_lines_hold() {
    let mut lines = 0;
    for line in LINES.lines().filter(|line| !line.starts_with('#')) {
        let columns: Vec<Vec<u16>> = line.split(';').take(5).map(text).collect();
        // (form, which column each of the five columns becomes)
        for (number, wanted) in [(1, [1, 1, 1, 3, 3]), (2, [2, 2, 2, 4, 4]), (5, [3; 5]), (6, [4; 5])] {
            for (source, wanted) in columns.iter().zip(wanted) {
                assert_eq!(normalized(number, source), columns[wanted], "form {number} of {source:X?}: {line}");
                assert_eq!(is_normalized(form(number), source), Ok(*source == columns[wanted]), "{line}");
            }
        }
        lines += 1;
    }
    assert!(lines > 80, "{lines}");
}

#[test]
fn every_code_point_is_what_windows_makes_of_it() {
    let mut planes = 0;
    for line in ANSWERS.lines().filter(|line| line.starts_with("hash ")) {
        let words: Vec<&str> = line.split(' ').collect();
        let number = match words[1] {
            "c" => 1,
            "d" => 2,
            "kc" => 5,
            _ => 6,
        };
        let plane: u32 = words[2].parse().unwrap();
        let mut hash = 2_166_136_261u32;
        let mut add = |value: u32| hash = (hash ^ value).wrapping_mul(16_777_619);
        for code in (plane << 16..(plane + 1) << 16).filter_map(char::from_u32) {
            let mut units = [0; 2];
            match normalize_into(form(number), code.encode_utf16(&mut units), 64) {
                (out, None) => {
                    add(out.len() as u32);
                    out.iter().for_each(|&unit| add(u32::from(unit)));
                }
                _ => add(0xFFFF),
            }
        }
        assert_eq!(format!("{hash:08X}"), words[3], "{line}");
        planes += 1;
    }
    assert_eq!(planes, 16);
}

#[test]
fn long_runs_of_marks_are_ordered_and_cut_where_the_room_ends() {
    // ("marks": no limit to a run.)
    let mut source = vec![u16::from(b'a')];
    source.extend([0x301; 500]);
    source.extend([0x323; 500]);
    let out = normalized(1, &source);
    assert_eq!((out.len(), out[0], out[1], out[500]), (1000, 0x1EA1, 0x323, 0x301));
    let (out, failure) = normalize_into(form(2), &source, 1000);
    assert_eq!((out.len(), failure), (1000, Some(Failure::Short(1000 + 3 + 0))));
}
