//! GetSysColor's answers against every colour the probes kept from
//! Windows (#2352): theme488.c's line of Server 2025 (run 50518402270),
//! scroll2252.c's (run 51857731710) and theme488b.c's with high contrast
//! off (Server 2022, run 50533952270). The caption and menu colours are
//! OTW's own look and are not compared.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const THEME488_2025: &str = include_str!("../testdata/theme488-windows2025.txt");
const SCROLL2252: &str = include_str!("../testdata/scroll2252-windows.txt");
const THEME488B_2022: &str = include_str!("../testdata/theme488b-hc-windows.txt");

const HIGHLIGHT: u32 = 13;
const HOTLIGHT: u32 = 26;

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap()
}

/// GetSysColor, as the probes print it: a COLORREF.
fn ours(index: u32) -> u32 {
    rgb_to_colorref(sys_color(index))
}

#[test]
fn the_highlight_and_the_hot_light_are_server_2025s() {
    let line = THEME488_2025.lines().find(|l| l.starts_with("COLOR_HIGHLIGHT ")).unwrap();
    let words: Vec<&str> = line.split_whitespace().collect();
    assert_eq!((words[0], words[2]), ("COLOR_HIGHLIGHT", "COLOR_HOTLIGHT"));
    assert_eq!((ours(HIGHLIGHT), ours(HOTLIGHT)), (hex(words[1]), hex(words[3])));
    assert_eq!(sys_color(HIGHLIGHT), 0x0078D4);
}

#[test]
fn the_colours_programs_draw_with_are_windows() {
    let mut seen = 0;
    for line in SCROLL2252.lines().filter_map(|l| l.strip_prefix("syscolor ")) {
        let (index, colour) = line.split_once(' ').unwrap();
        assert_eq!(ours(index.parse().unwrap()), hex(colour), "syscolor {line}");
        seen += 1;
    }
    assert_eq!(seen, 4);
    let off = THEME488B_2022.lines().skip_while(|l| !l.starts_with("off: IsThemeActive"));
    let mut seen = 0;
    for line in off.filter_map(|l| l.strip_prefix("  sys ")) {
        let (index, rest) = line.split_once(": GetSysColor ").unwrap();
        let index: u32 = index.parse().unwrap();
        let colour = hex(rest.split(' ').next().unwrap());
        // (Server 2022's highlight is another: D77800.)
        if index == HIGHLIGHT {
            assert_eq!(colour, 0xD7_7800);
        } else {
            assert_eq!(ours(index), colour, "sys {line}");
        }
        seen += 1;
    }
    assert!(seen >= 12, "{seen}");
}
