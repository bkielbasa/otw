//! A display's EDID, the part the kernel uses (#1764, and #23's screen
//! scaling): the panel's preferred (native) mode and its size in
//! millimetres. Pure: the raw block in (the firmware's
//! EFI_EDID_ACTIVE_PROTOCOL / EFI_EDID_DISCOVERED_PROTOCOL, `uefi`), the
//! facts out; tested on the host (`tests/baremetal_edid.rs`).
//!
//! Layout from VESA's E-EDID standard (release A2, EDID 1.4) as the UEFI
//! specification refers to it: the 8-byte header, the 128-byte base block
//! summing to 0, the screen size in centimetres at bytes 21 and 22, and
//! the first 18-byte detailed timing descriptor (at byte 54) being the
//! preferred timing mode, which for a panel is its native one.

/// What a base EDID block says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edid {
    /// The preferred timing's active pixels (None: no detailed timing
    /// there, or an interlaced one).
    pub preferred: Option<(u32, u32)>,
    /// The visible image's width and height in millimetres (the preferred
    /// timing's, else the block's centimetres; None when the display does
    /// not say, as a projector does not).
    pub size_mm: Option<(u32, u32)>,
}

const HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];
pub const BLOCK: usize = 128;

/// The base block's facts. None for anything not a base block (too
/// short, another header, a checksum that does not add up).
pub fn parse(raw: &[u8]) -> Option<Edid> {
    let block = raw.get(..BLOCK)?;
    if block[..8] != HEADER || block.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)) != 0 {
        return None;
    }
    let mut edid = Edid::default();
    let d = &block[54..72];
    // A pixel clock of 0 marks a display descriptor (a name, limits), not
    // a timing.
    let clock = u16::from_le_bytes([d[0], d[1]]);
    if clock != 0 {
        let width = d[2] as u32 | (d[4] as u32 & 0xF0) << 4;
        let height = d[5] as u32 | (d[7] as u32 & 0xF0) << 4;
        let interlaced = d[17] & 0x80 != 0;
        if width > 0 && height > 0 && !interlaced {
            edid.preferred = Some((width, height));
        }
        let w_mm = d[12] as u32 | (d[14] as u32 & 0xF0) << 4;
        let h_mm = d[13] as u32 | (d[14] as u32 & 0x0F) << 8;
        if w_mm > 0 && h_mm > 0 {
            edid.size_mm = Some((w_mm, h_mm));
        }
    }
    if edid.size_mm.is_none() && block[21] > 0 && block[22] > 0 {
        edid.size_mm = Some((block[21] as u32 * 10, block[22] as u32 * 10));
    }
    Some(edid)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A base block as a display sends it: `cm` the screen size byte
    /// pair, `dtd` the first descriptor; the checksum made to fit.
    fn block(cm: (u8, u8), dtd: [u8; 18]) -> [u8; 128] {
        let mut b = [0u8; 128];
        b[..8].copy_from_slice(&HEADER);
        b[8..10].copy_from_slice(&[0x4C, 0x2D]); // a maker's id
        b[18] = 1; // EDID 1.4
        b[19] = 4;
        b[21] = cm.0;
        b[22] = cm.1;
        b[54..72].copy_from_slice(&dtd);
        let sum = b.iter().fold(0u8, |s, &x| s.wrapping_add(x));
        b[127] = 0u8.wrapping_sub(sum);
        b
    }

    /// A detailed timing descriptor, laid out as E-EDID's section 3.10.2:
    /// the pixel clock in 10 kHz, active and blanking pixels and lines
    /// (low bytes, then the high nibbles together), sync (left 0 here),
    /// the image size in mm (low bytes, then the nibbles), border, flags.
    fn dtd(clock_10khz: u16, h: u32, h_blank: u32, v: u32, v_blank: u32, mm: (u32, u32), flags: u8) -> [u8; 18] {
        let mut d = [0u8; 18];
        d[0..2].copy_from_slice(&clock_10khz.to_le_bytes());
        d[2] = h as u8;
        d[3] = h_blank as u8;
        d[4] = ((h >> 8) << 4 | (h_blank >> 8)) as u8;
        d[5] = v as u8;
        d[6] = v_blank as u8;
        d[7] = ((v >> 8) << 4 | (v_blank >> 8)) as u8;
        d[12] = mm.0 as u8;
        d[13] = mm.1 as u8;
        d[14] = ((mm.0 >> 8) << 4 | (mm.1 >> 8)) as u8;
        d[17] = flags;
        d
    }

    #[test]
    fn a_15_inch_1080p_laptop_panel() {
        // CEA-861's 1920x1080 at 60 Hz: 148.5 MHz, 280 and 45 blanking;
        // a 344 x 194 mm panel (15.6 inches), 34 x 19 cm.
        let b = block((34, 19), dtd(14850, 1920, 280, 1080, 45, (344, 194), 0x18));
        assert_eq!(parse(&b), Some(Edid { preferred: Some((1920, 1080)), size_mm: Some((344, 194)) }));
    }

    #[test]
    fn large_native_modes_take_the_high_nibbles() {
        // A 2560x1600 panel (VESA's reduced blanking: 268.5 MHz, 160 and
        // 46), 286 x 179 mm; and a 3840x2160 monitor, 597 x 336 mm.
        let b = block((29, 18), dtd(26850, 2560, 160, 1600, 46, (286, 179), 0x18));
        assert_eq!(parse(&b).unwrap().preferred, Some((2560, 1600)));
        let b = block((60, 34), dtd(53328, 3840, 160, 2160, 62, (597, 336), 0x1A));
        let edid = parse(&b).unwrap();
        assert_eq!(edid, Edid { preferred: Some((3840, 2160)), size_mm: Some((597, 336)) });
    }

    #[test]
    fn without_a_size_in_the_timing_the_centimetres_count() {
        let b = block((52, 29), dtd(14850, 1920, 280, 1080, 45, (0, 0), 0x18));
        assert_eq!(parse(&b).unwrap().size_mm, Some((520, 290)));
        // A projector: no size at all.
        let b = block((0, 0), dtd(14850, 1920, 280, 1080, 45, (0, 0), 0x18));
        assert_eq!(parse(&b).unwrap().size_mm, None);
    }

    #[test]
    fn a_display_descriptor_or_an_interlaced_timing_is_no_preferred_mode() {
        // A name descriptor (tag 0xFC) where the timing would be.
        let mut name = [0u8; 18];
        name[3] = 0xFC;
        name[5..10].copy_from_slice(b"PANEL");
        assert_eq!(parse(&block((34, 19), name)), Some(Edid { preferred: None, size_mm: Some((340, 190)) }));
        let b = block((34, 19), dtd(7425, 1920, 280, 540, 22, (344, 194), 0x80 | 0x18));
        assert_eq!(parse(&b).unwrap().preferred, None);
    }

    #[test]
    fn only_a_whole_base_block_is_read() {
        let good = block((34, 19), dtd(14850, 1920, 280, 1080, 45, (344, 194), 0x18));
        assert_eq!(parse(&good[..127]), None, "too short");
        let mut bad = good;
        bad[60] ^= 1;
        assert_eq!(parse(&bad), None, "checksum");
        let mut header = good;
        header[0] = 0xFF;
        header[127] = header[127].wrapping_sub(0xFF);
        assert_eq!(parse(&header), None, "header");
        // An extension block after it is not looked at.
        let mut with_extension = [0u8; 256];
        with_extension[..128].copy_from_slice(&good);
        with_extension[128] = 0x02;
        assert_eq!(parse(&with_extension).unwrap().preferred, Some((1920, 1080)));
    }
}
