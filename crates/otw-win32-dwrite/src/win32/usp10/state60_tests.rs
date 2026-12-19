//! ScriptItemize's numbers under fDigitSubstitute and fOverrideDirection
//! replayed from Windows (#914): scripts/windows-oracle/uspprobe.c's
//! `state60` lines, run 50481309882 (Windows Server 2025 10.0.26100),
//! kept as `testdata/state60-windows.txt`: 28 texts in each of eight
//! SCRIPT_STATEs, five uDefaultLanguages, with fContextDigits and
//! without.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("testdata/state60-windows.txt");

/// The numbers of "[0 script 4 rtl 0 layoutrtl 0 state 0102] ..." items,
/// each item's in order (the last one read as hexadecimal when `hex`).
pub(super) fn fields(items: &str, hex: bool) -> Vec<Vec<u32>> {
    items
        .split('[')
        .skip(1)
        .map(|item| {
            let v: Vec<&str> = item.trim().trim_end_matches(']').split(' ').collect();
            let mut out = vec![v[0].parse().unwrap()];
            let n = v.len();
            for (k, pair) in v[1..].chunks(2).enumerate() {
                out.push(if hex && 2 + 2 * k == n - 1 { u32::from_str_radix(pair[1], 16).unwrap() } else { pair[1].parse().unwrap() });
            }
            out
        })
        .collect()
}

#[test]
fn numbers_with_digit_substitute_and_override_direction_are_windows() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for line in WINDOWS.lines() {
        let Some(rest) = line.strip_prefix("state60 (") else { continue };
        // "0031 0032) lang 0 context 0 state 0100: hr=00000000 [0 script 4 rtl 0 layoutrtl 0 state 0102]"
        let (text, rest) = rest.split_once(") ").unwrap();
        let (how, items) = rest.split_once(": hr=00000000").unwrap();
        let h: Vec<&str> = how.split(' ').collect();
        let (language, context, word): (u32, u32, u16) = (h[1].parse().unwrap(), h[3].parse().unwrap(), u16::from_str_radix(h[5], 16).unwrap());
        let text: Vec<u16> = text.split(' ').map(|h| u16::from_str_radix(h, 16).unwrap()).collect();
        // (position, fRTL, fLayoutRTL, the SCRIPT_STATE)
        let expected: Vec<(u32, u32, u32, u32)> = fields(items, true).iter().map(|f| (f[0], f[2], f[3], f[4])).collect();
        let got: Vec<(u32, u32, u32, u32)> = itemize_with(&text, &Controls { control: Some(language | context << 16), state: Some(word) })
            .into_iter()
            .map(|it| (it.pos as u32, u32::from(it.analysis.rtl()), u32::from(it.analysis.layout_rtl()), it.analysis.0 >> 16 & 0xFFFF))
            .collect();
        checked += 1;
        if got != expected {
            wrong.push(format!("{} {how}: {got:x?}, Windows {expected:x?}", String::from_utf16_lossy(&text)));
        }
    }
    assert_eq!(checked, 1232);
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
}

