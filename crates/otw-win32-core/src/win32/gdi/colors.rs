//! The system colours and the palettes: the default, halftone and VGA ones and the nearest entry.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Windows 95 default system colours, as `0x00RRGGBB`.
pub fn sys_color(index: u32) -> Rgb {
    use crate::win32::theme;
    // OTW's look (`theme`: dark or light, the user's choice) for what the
    // system draws (captions, frames); window and
    // button faces stay light, as programs draw
    // on them in black by default, and so does COLOR_SCROLLBAR, Windows'
    // own (c8c8c8, scroll2252 run 51857731710): a program's scroll bars
    // are light (#2252). So are the menu colours, Windows' own in the
    // light and the dark app mode, whatever the program asked for
    // (menu2654 run 52440826436): Qt 5 draws its menus' text in
    // COLOR_MENUTEXT on a ground of COLOR_BTNFACE (VLC, #2654); the menus
    // OTW draws take `theme::own_menu`. The tooltip colours stay Windows' own
    // (black on pale yellow): programs draw content on them, e.g. ILSpy's
    // Light theme gives its whole text view WPF's SystemColors.InfoColor
    // with its syntax colours on top, unreadable on a dark one (#469).
    // OTW's own tooltips use the theme's colours directly. With high
    // contrast on (#553), Windows' "High Contrast Black" whole. A colour
    // a program set with SetSysColors is that one (#2261).
    if let Some(set) = crate::win32::user::session_small::colour(index) {
        return set;
    }
    if crate::win32::access::high_contrast() {
        return crate::win32::access::HIGH_CONTRAST_COLOURS.get(index as usize).copied().unwrap_or(0);
    }
    match index {
        0 => 0xC8C8C8,                      // COLOR_SCROLLBAR
        1 => theme::desktop(),                // COLOR_BACKGROUND
        2 => theme::caption_active(),         // COLOR_ACTIVECAPTION
        3 => theme::caption_inactive(),       // COLOR_INACTIVECAPTION
        4 => 0xF0F0F0,                      // COLOR_MENU
        5 => 0xFFFFFF,                      // COLOR_WINDOW
        6 => 0x646464,                      // COLOR_WINDOWFRAME
        7 => 0x000000,                      // COLOR_MENUTEXT
        8 => 0x000000,                      // COLOR_WINDOWTEXT
        9 => theme::caption_text_active(),    // COLOR_CAPTIONTEXT
        10 => theme::caption_active(),        // COLOR_ACTIVEBORDER
        11 => theme::caption_inactive(),      // COLOR_INACTIVEBORDER
        12 => theme::raised(),                // COLOR_APPWORKSPACE
        // (Windows Server 2025's; Server 2022's is 0078D7. #2352, runs
        // 51865895353 and 50518402270.)
        13 => 0x0078D4,                     // COLOR_HIGHLIGHT
        14 => 0xFFFFFF,                     // COLOR_HIGHLIGHTTEXT
        15 => 0xF0F0F0,                     // COLOR_BTNFACE
        16 => 0xA0A0A0,                     // COLOR_BTNSHADOW
        17 => 0x6D6D6D,                     // COLOR_GRAYTEXT
        18 => 0x000000,                     // COLOR_BTNTEXT
        19 => theme::caption_text_inactive(), // COLOR_INACTIVECAPTIONTEXT
        20 => 0xFFFFFF,                     // COLOR_BTNHIGHLIGHT
        21 => 0x696969,                     // COLOR_3DDKSHADOW
        22 => 0xE3E3E3,                     // COLOR_3DLIGHT
        23 => 0x000000,                     // COLOR_INFOTEXT
        24 => 0xFFFFE1,                     // COLOR_INFOBK
        26 => 0x0066CC,                     // COLOR_HOTLIGHT
        27 => theme::caption_active(),        // COLOR_GRADIENTACTIVECAPTION
        28 => theme::caption_inactive(),      // COLOR_GRADIENTINACTIVECAPTION
        29 => 0x0078D4,                     // COLOR_MENUHILIGHT
        30 => 0xF0F0F0,                     // COLOR_MENUBAR
        _ => 0xF0F0F0,
    }
}

/// The twenty static colours of the Windows default palette.
pub fn default_palette() -> Vec<Rgb> {
    vec![
        0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xC0C0C0, 0xC0DCC0,
        0xA6CAF0, 0xFFFBF0, 0xA0A0A4, 0x808080, 0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF,
        0x00FFFF, 0xFFFFFF,
    ]
}

/// 256-entry palette used when the guest asks for 8-bit DIBs of a true-colour
/// bitmap: the static colours, a 6x6x6 cube and a grey ramp.
pub(super) fn halftone_palette() -> Vec<Rgb> {
    let statics = default_palette();
    let mut palette = Vec::with_capacity(256);
    palette.extend_from_slice(&statics[..10]);
    for r in 0..6u32 {
        for g in 0..6u32 {
            for b in 0..6u32 {
                palette.push((r * 51) << 16 | (g * 51) << 8 | b * 51);
            }
        }
    }
    while palette.len() < 246 {
        let level = ((palette.len() - 226) as u32 * 255 / 20) & 0xFF;
        palette.push(level << 16 | level << 8 | level);
    }
    palette.extend_from_slice(&statics[10..]);
    palette
}

/// The sixteen VGA colours used for 4-bit DIBs.
pub(super) fn vga_palette() -> Vec<Rgb> {
    vec![
        0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0x808080, 0xC0C0C0,
        0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
    ]
}

pub(super) fn nearest_index(palette: &[Rgb], color: Rgb) -> usize {
    let (r, g, b) = (
        (color >> 16) as i32 & 0xFF,
        (color >> 8) as i32 & 0xFF,
        color as i32 & 0xFF,
    );
    let mut best = 0;
    let mut best_distance = i32::MAX;
    for (index, entry) in palette.iter().enumerate() {
        let (er, eg, eb) = (
            (*entry >> 16) as i32 & 0xFF,
            (*entry >> 8) as i32 & 0xFF,
            *entry as i32 & 0xFF,
        );
        let distance = (r - er) * (r - er) + (g - eg) * (g - eg) + (b - eb) * (b - eb);
        if distance < best_distance {
            best_distance = distance;
            best = index;
            if distance == 0 {
                break;
            }
        }
    }
    best
}
