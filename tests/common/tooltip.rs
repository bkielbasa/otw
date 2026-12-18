//! Tooltips seen in real programs (#729): the pointer rested on a point,
//! the screenshot taken while the tip shows, and what the screen and the
//! common controls' state say.
//!
//! Include it with `#[path = "common/tooltip.rs"] mod tooltip;`.

#![allow(dead_code)]

use std::{cell::RefCell, fs, path::Path, rc::Rc};

use otw_vm::win32::SharedState;

/// COLOR_INFOBK as a screenshot holds it (0xRRGGBB).
pub const INFOBK: u32 = 0xFFFFE1;

/// Script steps that move the pointer onto the screen point `at`, nudge
/// it after a second (a move on the tool), wait past the initial delay
/// and write the screen to `shot`.
pub fn hover(at: (i32, i32), shot: &Path) -> String {
    let (x, y) = at;
    format!("m {x} {y}; t 1; m {} {y}; t 2; s {}", x + 2, shot.display())
}

/// The screen point to hover from `OTW_TIP_AT` ("x,y"), else `default`.
pub fn point(default: (i32, i32)) -> (i32, i32) {
    std::env::var("OTW_TIP_AT").ok().and_then(|v| v.split_once(',').and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)))).unwrap_or(default)
}

/// The texts the program's tooltips showed (the last few), its windows
/// gone or not.
pub fn texts(shared: &Rc<RefCell<SharedState>>) -> Vec<String> {
    let state = shared.borrow();
    let Some(controls) = state.gui.ext.find::<otw_vm::win32::comctl32::Controls>() else { return Vec::new() };
    controls.tips_shown.iter().map(|t| String::from_utf16_lossy(t)).collect()
}

/// The screenshot copied to `OTW_TIP_SHOTS/name` when that is set.
pub fn keep(shot: &Path, name: &str) {
    if let Some(keep) = std::env::var_os("OTW_TIP_SHOTS") {
        let _ = fs::create_dir_all(&keep);
        let _ = fs::copy(shot, Path::new(&keep).join(name));
    }
}

/// COLOR_INFOBK pixels in the band below the pointer at `at` where its
/// tip shows (10 to 50 pixels down, 20 left to 300 right).
pub fn infobk_below(shot: &Path, at: (i32, i32)) -> usize {
    let ppm = fs::read(shot).expect("the screenshot");
    let (width, pixels) = ppm_pixels(&ppm);
    let (x, y) = at;
    (y + 10..y + 50).flat_map(|py| (x - 20..x + 300).map(move |px| (px, py))).filter(|&(px, py)| px >= 0 && px < width && pixels.get((py * width + px) as usize) == Some(&INFOBK)).count()
}

/// A binary PPM's width and its pixels as 0xRRGGBB.
pub fn ppm_pixels(ppm: &[u8]) -> (i32, Vec<u32>) {
    let mut fields = Vec::new();
    let mut at = 0;
    while fields.len() < 4 {
        while ppm[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !ppm[at].is_ascii_whitespace() {
            at += 1;
        }
        fields.push(String::from_utf8_lossy(&ppm[start..at]).into_owned());
    }
    at += 1;
    let width: i32 = fields[1].parse().unwrap();
    (width, ppm[at..].chunks_exact(3).map(|c| (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2])).collect())
}
