//! The stop screen, drawn straight to the framebuffer.

#[path = "font.rs"]
mod font;

/// The font's pixel at (row, column) of glyph `index` (character - 32).
/// FONT_DATA holds each glyph's 7 rows of 5 columns in turn ('#' is ink).
fn glyph_pixel(index: usize, row: usize, column: usize) -> bool {
    font::FONT_DATA.get(index * 35 + row * 5 + column).is_some_and(|&b| b == b'#')
}

/// Stop screen: the message in white on blue, drawn straight to the
/// framebuffer (no memory needed).
pub unsafe fn blue_screen(info: &crate::BootInfo, message: &str, last_line: &str) {
    let (blue, white) = if info.bgr { (0x0000_00AAu32, 0x00FF_FFFFu32) } else { (0x00AA_0000u32, 0x00FF_FFFFu32) };
    for row in 0..info.height {
        for column in 0..info.width {
            *info.framebuffer.add(row * info.stride + column) = blue;
        }
    }
    let scale = 2;
    let put_text = |x0: usize, y0: usize, text: &str| {
        for (i, c) in text.chars().enumerate() {
            let code = c as u32;
            if !(32..127).contains(&code) {
                continue;
            }
            for row in 0..7 {
                for column in 0..5 {
                    if glyph_pixel((code - 32) as usize, row, column) {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                let x = x0 + i * 6 * scale + column * scale + dx;
                                let y = y0 + row * scale + dy;
                                if x < info.width && y < info.height {
                                    *info.framebuffer.add(y * info.stride + x) = white;
                                }
                            }
                        }
                    }
                }
            }
        }
    };
    put_text(40, 40, "OTW has stopped.");
    let per_line = (info.width.saturating_sub(80) / (6 * scale)).max(10);
    let chars: alloc::vec::Vec<char> = message.chars().collect();
    for (line, chunk) in chars.chunks(per_line).enumerate().take(20) {
        let text: alloc::string::String = chunk.iter().collect();
        put_text(40, 80 + line * 20, &text);
    }
    put_text(40, 80 + 22 * 20, last_line);
}

/// The crash screen (#28): `lines` in white on blue from the top left,
/// at `scale` (each character 6 by 10 pixels at 1).
pub unsafe fn crash_screen(info: &crate::BootInfo, lines: &[alloc::string::String], scale: usize) {
    let (blue, white) = if info.bgr { (0x0000_00AAu32, 0x00FF_FFFFu32) } else { (0x00AA_0000u32, 0x00FF_FFFFu32) };
    for row in 0..info.height {
        for column in 0..info.width {
            *info.framebuffer.add(row * info.stride + column) = blue;
        }
    }
    let (x0, y0) = (MARGIN * scale, MARGIN * scale);
    for (line, text) in lines.iter().enumerate() {
        for (i, c) in text.chars().enumerate() {
            let code = c as u32;
            if !(32..127).contains(&code) {
                continue;
            }
            for row in 0..7 {
                for column in 0..5 {
                    if !glyph_pixel((code - 32) as usize, row, column) {
                        continue;
                    }
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let x = x0 + (i * 6 + column) * scale + dx;
                            let y = y0 + (line * 10 + row) * scale + dy;
                            if x < info.width && y < info.height {
                                *info.framebuffer.add(y * info.stride + x) = white;
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The crash screen's margin, in unscaled pixels.
pub const MARGIN: usize = 12;

/// The crash screen's QR code (#485): dark modules on a light square at
/// `place` (`otw_vm::kernel::crash::qr_place`).
pub unsafe fn crash_qr(info: &crate::BootInfo, code: &otw_vm::kernel::crash::qr::QrCode, place: &otw_vm::kernel::crash::QrPlace) {
    let (light, dark) = (0x00FF_FFFFu32, 0u32);
    for py in 0..place.side {
        for px in 0..place.side {
            let (x, y) = (place.x + px, place.y + py);
            if x >= info.width || y >= info.height {
                continue;
            }
            // The four-module border is light.
            let (mx, my) = ((px / place.module).wrapping_sub(4), (py / place.module).wrapping_sub(4));
            let colour = if code.dark(mx, my) { dark } else { light };
            *info.framebuffer.add(y * info.stride + x) = colour;
        }
    }
}

/// The crash screen's scale for a screen of `width` by `height` pixels,
/// and the characters it then holds across and down.
pub fn crash_layout(width: usize, height: usize) -> (usize, usize, usize) {
    let scale = if width >= 1600 && height >= 1000 { 2 } else { 1 };
    let columns = (width / scale).saturating_sub(2 * MARGIN) / 6;
    let rows = (height / scale).saturating_sub(2 * MARGIN) / 10;
    (scale, columns, rows)
}

/// A line of text alone on a black screen (the machine is stopped: "It is
/// now safe to turn off your computer"), in the glyphs of the stop screen.
pub unsafe fn black_screen(info: &crate::BootInfo, text: &str) {
    for row in 0..info.height {
        for column in 0..info.width {
            *info.framebuffer.add(row * info.stride + column) = 0;
        }
    }
    let scale = 2;
    let width = text.chars().count() * 6 * scale;
    let (x0, y0) = (info.width.saturating_sub(width) / 2, info.height / 2);
    for (i, c) in text.chars().enumerate() {
        let code = c as u32;
        if !(32..127).contains(&code) {
            continue;
        }
        for row in 0..7 {
            for column in 0..5 {
                if glyph_pixel((code - 32) as usize, row, column) {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let (x, y) = (x0 + i * 6 * scale + column * scale + dx, y0 + row * scale + dy);
                            if x < info.width && y < info.height {
                                *info.framebuffer.add(y * info.stride + x) = 0x00FF_A500;
                            }
                        }
                    }
                }
            }
        }
    }
}
