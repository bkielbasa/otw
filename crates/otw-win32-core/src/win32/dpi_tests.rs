#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// An EDID 1.4 block of a panel `cm` in centimetres whose first detailed
/// timing says `mm`, its checksum made right.
fn edid(cm: (u8, u8), mm: Option<(u32, u32)>) -> Vec<u8> {
    let mut block = vec![0u8; 128];
    block[..8].copy_from_slice(&EDID_HEADER);
    block[18] = 1;
    block[19] = 4;
    block[21] = cm.0;
    block[22] = cm.1;
    if let Some((w, h)) = mm {
        // A pixel clock, then the image size's low bytes and high nibbles.
        block[54] = 0x02;
        block[55] = 0x3A;
        block[66] = (w & 0xFF) as u8;
        block[67] = (h & 0xFF) as u8;
        block[68] = (((w >> 8) as u8) << 4) | ((h >> 8) as u8 & 0xF);
    }
    let sum = block[..127].iter().fold(0u8, |s, &b| s.wrapping_add(b));
    block[127] = 0u8.wrapping_sub(sum);
    block
}

#[test]
fn scales_and_dpis_convert_both_ways() {
    assert_eq!(SCALES.map(dpi_of), [96, 120, 144, 168, 192]);
    assert_eq!([96, 120, 144, 168, 192].map(percent_of), SCALES);
    assert_eq!(percent_of(110), 115, "a custom LogPixels, to the nearest");
}

/// dpi23.c: Windows' metrics scale by MulDiv, a half away from 0.
#[test]
fn values_scale_as_windows_scales_its_metrics() {
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(17, d)), [21, 26, 30, 34, 43], "iScrollWidth");
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(22, d)), [28, 33, 39, 44, 55], "iCaptionHeight");
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(19, d)), [24, 29, 33, 38, 48], "iMenuHeight");
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(1, d)), [1, 2, 2, 2, 3], "iBorderWidth");
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(-12, d)), [-15, -18, -21, -24, -30], "a font's lfHeight");
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(75, d)), [94, 113, 131, 150, 188], "icon spacing");
    assert_eq!(unscale(26, 144), 17);
    assert_eq!(unscale(-18, 144), -12);
    assert_eq!(unscale(1920, 144), 1280);
}

#[test]
fn an_edid_gives_its_panels_size() {
    // A 15.6" panel of 344 x 194 mm (the basic size: 34 x 19 cm).
    assert_eq!(edid_size_mm(&edid((34, 19), Some((344, 194)))), Some((344, 194)));
    // Without a detailed timing: the centimetres.
    assert_eq!(edid_size_mm(&edid((34, 19), None)), Some((340, 190)));
    // A size over 255 mm takes the high nibbles (a 27" monitor).
    assert_eq!(edid_size_mm(&edid((60, 34), Some((597, 336)))), Some((597, 336)));
    // The aspect ratio where the size belongs (16 x 9): the centimetres.
    assert_eq!(edid_size_mm(&edid((34, 19), Some((16, 9)))), Some((340, 190)));
    // A projector says no size.
    assert_eq!(edid_size_mm(&edid((0, 0), None)), None);
    // Not an EDID: a wrong checksum, a wrong header, too short.
    let mut bad = edid((34, 19), Some((344, 194)));
    bad[127] ^= 1;
    assert_eq!(edid_size_mm(&bad), None);
    let mut bad = edid((34, 19), Some((344, 194)));
    bad[0] = 1;
    assert_eq!(edid_size_mm(&bad), None);
    assert_eq!(edid_size_mm(&[0u8; 64]), None);
}

#[test]
fn a_panels_dpi_is_its_pixels_over_its_size() {
    assert_eq!(panel_dpi((1920, 1080), (344, 194)), 142, "15.6 inch");
    assert_eq!(panel_dpi((1920, 1080), (309, 174)), 158, "14 inch");
    assert_eq!(panel_dpi((1920, 1080), (531, 299)), 92, "24 inch");
    assert_eq!(panel_dpi((1920, 1080), (0, 0)), 96, "no size");
}

/// Windows' Settings lists the scales a resolution holds: 1920 x 1080 up
/// to 175 %, 1366 x 768 up to 125 %.
#[test]
fn a_screen_offers_the_scales_that_leave_room() {
    assert_eq!(offered((1920, 1080)), vec![100, 125, 150, 175]);
    assert_eq!(offered((1366, 768)), vec![100, 125]);
    assert_eq!(offered((1024, 768)), vec![100]);
    assert_eq!(offered((800, 600)), vec![100]);
    assert_eq!(offered((2560, 1600)), vec![100, 125, 150, 175, 200]);
    assert_eq!(offered((3840, 2160)), SCALES.to_vec());
}

/// The rule: the largest scale whose DPI the panel reaches, no more than
/// the screen offers.
#[test]
fn the_panels_size_recommends_a_scale() {
    let fhd = (1920, 1080);
    assert_eq!(recommended(fhd, Some((344, 194))), 125, "15.6 inch laptop, 142 DPI");
    assert_eq!(recommended(fhd, Some((309, 174))), 150, "14 inch, 158 DPI");
    assert_eq!(recommended(fhd, Some((294, 165))), 150, "13.3 inch, 166 DPI");
    assert_eq!(recommended(fhd, Some((277, 156))), 175, "12.5 inch, 176 DPI");
    assert_eq!(recommended(fhd, Some((531, 299))), 100, "24 inch monitor, 92 DPI");
    assert_eq!(recommended((2560, 1440), Some((597, 336))), 100, "27 inch QHD, 109 DPI");
    assert_eq!(recommended((3840, 2160), Some((597, 336))), 150, "27 inch 4K, 163 DPI");
    assert_eq!(recommended((2560, 1600), Some((302, 189))), 200, "14 inch 2.5K, 215 DPI");
    assert_eq!(recommended((3840, 2160), Some((344, 194))), 200, "15.6 inch 4K: at most 200 %");
    assert_eq!(recommended((1366, 768), Some((294, 165))), 100, "13.3 inch HD, 118 DPI");
    assert_eq!(recommended((1280, 800), Some((150, 94))), 125, "a 7 inch panel: what 1280 x 800 holds");
    assert_eq!(recommended(fhd, None), 100, "no size known (QEMU)");
    assert_eq!(recommended((1280, 800), Some((339, 212))), 100, "QEMU's EDID: 100 DPI");
}

#[test]
fn the_kept_scale_is_one_of_the_steps() {
    assert_eq!(parse_scale("125"), Some(125));
    assert_eq!(parse_scale(" 150%\r\n"), Some(150));
    assert_eq!(parse_scale("110"), None);
    assert_eq!(parse_scale("big"), None);
}

#[test]
fn a_users_dpi_is_theirs_else_the_recommended_one() {
    assert_eq!(recommended_scale(), 100);
    assert_eq!(user_dpi(None), 96);
    set_recommended(125);
    assert_eq!(recommended_scale(), 125);
    assert_eq!(user_dpi(None), 120);
    assert_eq!(user_dpi(Some(144)), 144);
    assert_eq!(user_dpi(Some(110)), 110, "a custom scale");
    assert_eq!(user_dpi(Some(10)), 120, "not a scale: the recommended one");
    set_recommended(130);
    assert_eq!(recommended_scale(), 100, "not a step");
    assert_eq!(system_dpi(), 96, "until a log-on sets it");
    set_system_dpi(144);
    assert_eq!(system_dpi(), 144);
    set_system_dpi(1000);
    assert_eq!(system_dpi(), MOST_DPI);
    set_system_dpi(96);
}
