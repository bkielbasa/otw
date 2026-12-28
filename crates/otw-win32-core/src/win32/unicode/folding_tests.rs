//! FoldString's text against what Windows printed for `kern2260.c`'s
//! `fold case` lines (#2260).

use super::*;

/// (flags, text, Windows' answer: the units, or the error)
type Case = (u32, &'static [u16], Result<&'static [u16], u32>);

/// Windows Server 2025 and 2022, GitHub Actions run 52391478905.
const CASES: &[Case] = &[
    (0x90, &[0x2460, 0xFF11], Ok(&[0x31, 0x31])),
    (0xC0, &[0xE9, 0x661], Ok(&[0x65, 0x301, 0x31])),
    (0xA0, &[0x65, 0x301, 0x661], Ok(&[0xE9, 0x31])),
    (0x2080, &[0xC6, 0x661], Ok(&[0x41, 0x45, 0x31])),
    (0x2020, &[0xC6], Err(1004)),
    (0x2040, &[0xC6], Err(1004)),
    (0x100, &[0x61], Err(1004)),
    (0x90, &[0x2474], Ok(&[0x31])),
    (0x30, &[0xFF76, 0xFF9E], Ok(&[0x30AC])),
    (0x50, &[0x1C4], Ok(&[0x44, 0x5A, 0x30C])),
    (0x2010, &[0x1C4, 0xFF21], Ok(&[0x44, 0x17D, 0x41])),
    (0x50, &[0x1E9B], Ok(&[0x73, 0x307])),
    (0x20, &[0x1E9B, 0x323], Ok(&[0x1E9B, 0x323])),
    (0x40, &[0xD834, 0xDD5E], Ok(&[0xD834, 0xDD57, 0xD834, 0xDD65])),
    (0x20, &[0x958], Ok(&[0x915, 0x93C])),
    (0x40, &[0xD800, 0x7A], Err(1113)),
    (0x20, &[0xD800, 0x7A], Err(1113)),
    (0x10, &[0xD835, 0xDC00], Ok(&[0x41])),
    (0x80, &[0xD835, 0xDFCE], Ok(&[0x30])),
    // ("fold pairs", run 52394652215.)
    (0x10, &[0xD834, 0xDD5E], Ok(&[0xD834, 0xDD57, 0xD834, 0xDD65])),
    (0x10, &[0xD83C, 0xDD10, 0x61], Ok(&[0x28, 0x41, 0x29, 0x61])),
    (0x80, &[0xD801, 0xDCA9], Ok(&[0x39])),
    (0x2000, &[0xD835, 0xDC00], Ok(&[0xD835, 0xDC00])),
    (0x80, &[0xD800, 0x661], Ok(&[0xD800, 0x31])),
];

#[test]
fn every_case_is_folded_as_windows_folds_it() {
    for &(flags, text, wanted) in CASES {
        assert_eq!(fold_string(text, flags).as_deref(), wanted.as_deref().map_err(|e| e), "{flags:#x} {text:x?}");
    }
}

fn text(units: &[u32]) -> Vec<u16> {
    super::units(units)
}

#[test]
fn every_character_taken_apart_comes_together_again_but_for_the_ones_unicode_keeps_apart() {
    let mut kept_apart = 0;
    for code in (1..=0x2_FFFF).filter(|&code| char::from_u32(code).is_some()) {
        let one = text(&[code]);
        let Ok(apart) = fold_string(&one, MAP_COMPOSITE) else {
            assert!(no_character(code), "{code:#x}");
            assert_eq!(fold_string(&one, MAP_FOLDCZONE), Err(1113), "{code:#x}");
            continue;
        };
        assert_eq!(fold_string(&apart, MAP_COMPOSITE).unwrap(), apart, "{code:#x}: all the way");
        let again = fold_string(&apart, MAP_PRECOMPOSED).unwrap();
        assert_eq!(fold_string(&one, MAP_PRECOMPOSED).unwrap(), again, "{code:#x}");
        if again != one {
            kept_apart += 1;
        }
    }
    // (All of Unicode's; the generator checks the BMP's against Windows.)
    assert_eq!(kept_apart, fold::APART.len() - fold::TOGETHER.len());
}

#[test]
fn hangul_and_marks_out_of_order_are_put_in_order() {
    assert_eq!(fold_string(&[0xAC01], MAP_COMPOSITE).unwrap(), [0x1100, 0x1161, 0x11A8]);
    assert_eq!(fold_string(&[0x1100, 0x1161, 0x11A8], MAP_PRECOMPOSED).unwrap(), [0xAC01]);
    // A letter, a circumflex over it and a dot below: the dot is first.
    assert_eq!(fold_string(&[0x61, 0x302, 0x323], MAP_COMPOSITE).unwrap(), [0x61, 0x323, 0x302]);
    assert_eq!(fold_string(&[0x61, 0x302, 0x323], MAP_PRECOMPOSED).unwrap(), [0x1EAD]);
    // A second mark of the same class is blocked by the first.
    assert_eq!(fold_string(&[0x61, 0x302, 0x30A], MAP_PRECOMPOSED).unwrap(), [0xE2, 0x30A]);
    assert_eq!(fold_string(&[0x61, 0x335, 0x30A], MAP_PRECOMPOSED).unwrap(), [0xE5, 0x335]);
    // A mark of Unicode 12, which Windows does not know: it stays.
    assert_eq!(fold_string(&[0x61, 0x302, 0x1ABF], MAP_COMPOSITE).unwrap(), [0x61, 0x302, 0x1ABF]);
}

#[test]
fn the_tables_are_in_order() {
    for runs in [fold::DIGITS, fold::ZONE, fold::LIGATURES] {
        assert!(runs.windows(2).all(|two| two[0].1 < two[1].0));
        assert!(runs.iter().all(|run| run.0 <= run.1));
    }
    for long in [fold::DIGITS_LONG, fold::ZONE_LONG, fold::LIGATURES_LONG] {
        assert!(long.windows(2).all(|two| two[0].0 < two[1].0));
    }
    assert!(fold::CLASSES.windows(2).all(|two| two[0].1 < two[1].0));
}
