//! The pages of Settings (#1822): each its symbol in white on a rounded
//! tile of its own colour, so the list reads as one family on either look
//! and each page is told by shape as well as colour.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::set::{fill, rect, PAPER};
use super::symbols::{self, Mark};
use super::{Art, Layer, Page, Paint};
use crate::win32::gfx::Rgb;

/// How large the symbol is on its tile.
const ON_TILE: f32 = 0.66;
/// The tile's corners, in units.
const TILE_RADIUS: f32 = 6.0;

/// A page's tile colour and symbol.
fn of(page: Page) -> (Rgb, Vec<Layer>) {
    let symbol = |art: Art| symbols::layers(art).unwrap_or_default();
    match page {
        Page::Account => (0x4C8DFF, symbols::mark(Mark::Person)),
        Page::Personalise => (0x8A5CF5, symbols::mark(Mark::Palette)),
        Page::Fonts => (0xC2478F, symbols::mark(Mark::Letter)),
        Page::Taskbar => (0x5B6B8C, symbols::mark(Mark::Taskbar)),
        Page::Users => (0x1E9E94, symbols::mark(Mark::People)),
        Page::Display => (0x2F6AD0, symbol(Art::Display)),
        Page::Sound => (0xE97F1E, symbol(Art::Speaker)),
        Page::Notifications => (0xE0453A, symbol(Art::Bell)),
        Page::Clipboard => (0xB9792A, symbols::mark(Mark::Clipboard)),
        Page::Launcher => (0x5468FF, symbols::mark(Mark::Search)),
        Page::DateTime => (0x1A8CC4, symbol(Art::Clock)),
        Page::Keyboard => (0x6B7A90, symbol(Art::Keyboard)),
        Page::Network => (0x2C7BE5, symbol(Art::Network)),
        Page::Bluetooth => (0x3B6FE0, symbol(Art::Bluetooth)),
        Page::Apps => (0x2E9F4D, symbols::mark(Mark::Apps)),
        Page::Firewall => (0xD9532C, symbols::mark(Mark::Wall)),
        Page::Updates => (0x2F6AD0, symbol(Art::Update)),
        Page::Install => (0x2B8A6E, symbols::mark(Mark::Install)),
        Page::About => (0x6B7A90, symbols::mark(Mark::About)),
    }
}

/// The shapes of a page's icon: its tile, its symbol made smaller on it in
/// white (what the symbol cuts, the tile's colour).
pub(super) fn layers(page: Page) -> Vec<Layer> {
    let (colour, symbol) = of(page);
    let shift = 16.0 * (1.0 - ON_TILE);
    let tile = rect(2.0, 2.0, 30.0, 30.0, TILE_RADIUS);
    let mut out = vec![fill(tile.clone(), colour)];
    for layer in symbol {
        let paint = match layer.paint {
            Paint::Ink => Paint::Fill(PAPER),
            Paint::Faint => Paint::Fill(super::blend(PAPER, colour, 110)),
            Paint::Cut => Paint::Fill(colour),
            fill => fill,
        };
        // What a cut paints stays on the tile.
        let clip = layer.clip.map(|c| c.scaled(ON_TILE, shift, shift)).or_else(|| (layer.paint == Paint::Cut).then(|| tile.clone()));
        out.push(Layer { shape: layer.shape.scaled(ON_TILE, shift, shift), paint, clip });
    }
    out
}
