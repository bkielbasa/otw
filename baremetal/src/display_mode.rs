//! Which firmware (GOP) mode the kernel sets at boot (#1764). Pure, tested
//! on the host (`tests/baremetal_edid.rs`); `main::choose_mode` lists the
//! modes and sets the one chosen.
//!
//! A panel driven at anything but its native mode is scaled by the panel
//! or the GPU by a non-integer factor, which blurs every glyph. So, in
//! order:
//! 1. the mode chosen in Settings, when the firmware lists it;
//! 2. the display's preferred (native) mode from its EDID, when listed;
//! 3. the mode the firmware booted in, when it is the largest listed (a
//!    laptop's firmware starts the panel at its native mode, which is
//!    the largest it lists);
//! 4. else (a virtual machine's firmware starts small and lists many) the
//!    largest up to 1920x1080, as before;
//! 5. else the largest.
//!
//! Only modes the desktop can draw are listed (`usable`).

/// A mode the firmware lists: its number and size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listed {
    pub number: u32,
    pub width: u32,
    pub height: u32,
}

/// The largest the desktop draws (its framebuffer mapping and buffers).
pub const MAX_SIDE: u32 = 4096;

/// Whether the kernel can use a mode: a linear framebuffer of 32-bit
/// pixels (pixel format 0, RGB, or 1, BGR) and no side past `MAX_SIDE`.
pub fn usable(pixel_format: u32, width: u32, height: u32) -> bool {
    pixel_format <= 1 && width > 0 && height > 0 && width <= MAX_SIDE && height <= MAX_SIDE
}

/// The mode to set (None: none listed).
pub fn choose(listed: &[Listed], wanted: Option<(u32, u32)>, native: Option<(u32, u32)>, current: u32) -> Option<u32> {
    let find = |size: (u32, u32)| listed.iter().find(|m| (m.width, m.height) == size).map(|m| m.number);
    let area = |m: &&Listed| m.width as u64 * m.height as u64;
    let largest = listed.iter().max_by_key(area);
    if let Some(number) = wanted.and_then(find).or_else(|| native.and_then(find)) {
        return Some(number);
    }
    if let (Some(booted), Some(largest)) = (listed.iter().find(|m| m.number == current), largest) {
        if area(&booted) == area(&largest) {
            return Some(current);
        }
    }
    listed.iter().filter(|m| m.width <= 1920 && m.height <= 1080).max_by_key(area).or(largest).map(|m| m.number)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modes(sizes: &[(u32, u32)]) -> alloc::vec::Vec<Listed> {
        sizes.iter().enumerate().map(|(i, &(width, height))| Listed { number: i as u32, width, height }).collect()
    }

    /// A laptop's GOP: a few modes up to the panel's.
    const LAPTOP_2560: &[(u32, u32)] = &[(640, 480), (800, 600), (1024, 768), (1280, 800), (1920, 1200), (2560, 1600)];
    /// OVMF's: many, larger than the window, booted at 800x600 (mode 1).
    const OVMF: &[(u32, u32)] = &[(640, 480), (800, 600), (1024, 768), (1280, 1024), (1920, 1080), (1920, 1200), (2560, 1600), (3840, 2160)];

    #[test]
    fn the_settings_choice_wins_over_everything() {
        let listed = modes(LAPTOP_2560);
        assert_eq!(choose(&listed, Some((1280, 800)), Some((2560, 1600)), 5), Some(3));
        // One the firmware does not list is passed over.
        assert_eq!(choose(&listed, Some((1366, 768)), Some((2560, 1600)), 5), Some(5));
    }

    #[test]
    fn the_edids_native_mode_comes_next_even_past_1080p() {
        let listed = modes(LAPTOP_2560);
        assert_eq!(choose(&listed, None, Some((2560, 1600)), 0), Some(5));
        // A 1920x1200 panel the firmware booted at 1024x768.
        assert_eq!(choose(&listed, None, Some((1920, 1200)), 2), Some(4));
        // EDID names a mode not listed: the next rules.
        assert_eq!(choose(&listed, None, Some((3000, 2000)), 5), Some(5));
    }

    #[test]
    fn without_edid_the_mode_booted_in_when_it_is_the_largest() {
        let listed = modes(LAPTOP_2560);
        assert_eq!(choose(&listed, None, None, 5), Some(5), "native 2560x1600, not 1920x1080 or smaller");
        let n150 = modes(&[(640, 480), (800, 600), (1024, 768), (1920, 1080)]);
        assert_eq!(choose(&n150, None, None, 3), Some(3));
    }

    #[test]
    fn a_virtual_machine_keeps_the_largest_up_to_1080p() {
        // OVMF booted small: as before, 1920x1080 rather than 3840x2160.
        let listed = modes(OVMF);
        assert_eq!(choose(&listed, None, None, 1), Some(4));
        // Nothing that small: the largest.
        let big = modes(&[(2560, 1440), (3840, 2160)]);
        assert_eq!(choose(&big, None, None, 7), Some(1));
        assert_eq!(choose(&[], None, None, 0), None);
    }

    #[test]
    fn only_linear_32_bit_modes_the_desktop_can_draw_are_usable() {
        assert!(usable(0, 3840, 2160));
        assert!(usable(1, 4096, 4096));
        assert!(!usable(1, 7680, 4320));
        assert!(!usable(2, 1920, 1080), "a bit mask format");
        assert!(!usable(3, 1920, 1080), "no framebuffer (blt only)");
    }
}
