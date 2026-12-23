//! Text shortened with "..." to fit a width: DrawText's DT_END_ELLIPSIS,
//! DT_WORD_ELLIPSIS and DT_PATH_ELLIPSIS (#1496), and the controls that
//! cut their labels the same way (a list's columns, a toolbar's
//! buttons).
//!
//! Measured on Windows (scripts/windows-oracle/dtell1496.c, run
//! 51215738741, Server 2025 and 2022; kept as
//! `testdata/dtell1496-windows.txt`, replayed by `ellipsis_tests`), in
//! Tahoma -11, Segoe UI -12 and MS Sans Serif -11:
//!
//! - DT_END_ELLIPSIS: a line wider than the rectangle is the longest
//!   start of it that fits with "..." after it, and at least its first
//!   character: "Hello World" in Tahoma is "Hello W..." in 48, "H..." in
//!   anything up to 26 (0 too), "W" in 9 "W..." (wider than "W" itself).
//! - DT_WORD_ELLIPSIS: on a line of its own the same as DT_END_ELLIPSIS,
//!   cut inside a word ("Supercalifr..."), not at word ends.
//! - DT_PATH_ELLIPSIS: a backslash or a colon parts a path ('/' does
//!   not, and a line with neither is left whole, however wide). What is
//!   after the last stays, with it; the start before it is the longest
//!   that fits with "..." after it, down to nothing: "C:\Program
//!   Files\...\file name.txt", "...\file name.txt" in 0, "...:\tValue
//!   here". A line that ends with its backslash, or whose shortest form
//!   is no narrower than it ("a\b": "...\b"), is left whole.
//! - Over several lines DT_END_ELLIPSIS and DT_PATH_ELLIPSIS cut the last
//!   line alone, DT_WORD_ELLIPSIS each (`gdi::draw_text_modify`).
//! - A raster font's tmOverhang is not counted in the fit.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// "...", what a cut line ends with.
pub const DOTS: [u16; 3] = [b'.' as u16; 3];
const BACKSLASH: u16 = b'\\' as u16;
const COLON: u16 = b':' as u16;

/// Which ellipsis a DrawText format asks for (DT_PATH_ELLIPSIS before
/// DT_END_ELLIPSIS and DT_WORD_ELLIPSIS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ellipsis {
    End,
    Path,
    Word,
}

pub const DT_END_ELLIPSIS: u32 = 0x8000;
pub const DT_PATH_ELLIPSIS: u32 = 0x4000;
pub const DT_WORD_ELLIPSIS: u32 = 0x40000;
pub const DT_MODIFYSTRING: u32 = 0x10000;

impl Ellipsis {
    pub fn of(format: u32) -> Option<Ellipsis> {
        if format & DT_PATH_ELLIPSIS != 0 {
            Some(Ellipsis::Path)
        } else if format & DT_END_ELLIPSIS != 0 {
            Some(Ellipsis::End)
        } else if format & DT_WORD_ELLIPSIS != 0 {
            Some(Ellipsis::Word)
        } else {
            None
        }
    }

    /// `line` as this ellipsis shortens it to `room` (None: it fits or is
    /// left whole), measured by `width`.
    pub fn cut(self, line: &[u16], room: i32, width: impl Fn(&[u16]) -> i32) -> Option<Vec<u16>> {
        if line.is_empty() || width(line) <= room {
            return None;
        }
        match self {
            Ellipsis::End | Ellipsis::Word => Some(end_cut(line, room, 1, &width)),
            Ellipsis::Path => path_cut(line, room, &width),
        }
    }
}

/// Whether a cut after `n` code units would split a surrogate pair.
fn splits_pair(text: &[u16], n: usize) -> bool {
    n > 0 && n < text.len() && (0xDC00..0xE000).contains(&text[n])
}

/// How many code units of `text` stay before "...": the most, below all
/// of it, for which `fits` holds, else the fewest of at least `min_kept`
/// (rounded up to a whole character). Never inside a surrogate pair.
pub fn kept_before_dots(text: &[u16], min_kept: usize, fits: impl Fn(usize) -> bool) -> usize {
    let least = (min_kept.min(text.len())..=text.len()).find(|&n| !splits_pair(text, n)).unwrap_or(text.len());
    (least..text.len()).rev().filter(|&n| !splits_pair(text, n)).find(|&n| fits(n)).unwrap_or(least)
}

/// `text` cut to `room` with "..." at its end: the longest start whose
/// width with the dots' after it fits, at least `min_kept` code units
/// (DrawText keeps one; a list's column none). `text` whole when it
/// fits.
pub fn end_ellipsis(text: &[u16], room: i32, min_kept: usize, width: impl Fn(&[u16]) -> i32) -> Vec<u16> {
    if width(text) <= room {
        return text.to_vec();
    }
    end_cut(text, room, min_kept, &width)
}

fn end_cut(text: &[u16], room: i32, min_kept: usize, width: &impl Fn(&[u16]) -> i32) -> Vec<u16> {
    let dots = width(&DOTS);
    let kept = kept_before_dots(text, min_kept, |n| width(&text[..n]) + dots <= room);
    [&text[..kept], &DOTS[..]].concat()
}

/// DT_PATH_ELLIPSIS of a line too wide for `room`.
fn path_cut(line: &[u16], room: i32, width: &impl Fn(&[u16]) -> i32) -> Option<Vec<u16>> {
    let last = line.iter().rposition(|&u| u == BACKSLASH || u == COLON)?;
    if last + 1 == line.len() {
        return None;
    }
    let (head, tail) = line.split_at(last);
    let made = |n: usize| [&head[..n], &DOTS[..], tail].concat();
    let shortest = made(0);
    if width(&shortest) >= width(line) {
        return None;
    }
    let kept = kept_before_dots(head, 0, |n| width(&made(n)) <= room);
    Some(made(kept))
}
