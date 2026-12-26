//! The system's icon metrics: how far apart icons are, whether their
//! titles wrap, and the font of the titles (ICONMETRICS;
//! SPI_GETICONMETRICS and SPI_SETICONMETRICS, the spacings' and the
//! font's own actions, SM_CXICONSPACING and SM_CYICONSPACING).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const SPI_ICONHORIZONTALSPACING: u32 = 0x0D;
const SPI_ICONVERTICALSPACING: u32 = 0x18;
const SPI_GETICONTITLEWRAP: u32 = 0x19;
const SPI_SETICONTITLEWRAP: u32 = 0x1A;
const SPI_GETICONTITLELOGFONT: u32 = 0x1F;
const SPI_SETICONTITLELOGFONT: u32 = 0x22;
const SPI_GETICONMETRICS: u32 = 0x2D;
const SPI_SETICONMETRICS: u32 = 0x2E;
/// sizeof(ICONMETRICSA): four numbers and a LOGFONTA.
const ICONMETRICS_SIZE: u32 = 76;

/// The system's icon metrics (#1201). Windows 10's as found (Windows
/// Server 2025 and 2022, `scripts/windows-oracle/lv1066.c`: "icon
/// metrics 75 x 75 wrap 1 font 'Segoe UI' -12"), until a program sets
/// others; a list view takes its large icons' spacing and its own font
/// from them. Nothing is broadcast when they change: Windows sends
/// WM_SETTINGCHANGE only for SPIF_SENDCHANGE (with SPIF_UPDATEINIFILE:
/// `sysparams`), and the list views of the
/// probe that set them heard nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconMetrics {
    /// iHorzSpacing and iVertSpacing: SM_CXICONSPACING and
    /// SM_CYICONSPACING.
    pub spacing: (i32, i32),
    /// iTitleWrap.
    pub wrap: bool,
    /// lfFont, a LOGFONTA.
    pub font: Vec<u8>,
}

impl Default for IconMetrics {
    fn default() -> Self {
        Self { spacing: (75, 75), wrap: true, font: system_logfont() }
    }
}

impl IconMetrics {
    /// Windows' own at `dpi` (#23, dpi23.c: the spacing and the font's
    /// height scaled, 113 x 113 and -18 at 144).
    pub fn at_dpi(dpi: u32) -> Self {
        let mut metrics = Self::default();
        if dpi != crate::win32::dpi::BASE_DPI {
            metrics.spacing = (crate::win32::dpi::scale(metrics.spacing.0, dpi), crate::win32::dpi::scale(metrics.spacing.1, dpi));
            metrics.font = scaled_logfont(&metrics.font, dpi);
        }
        metrics
    }

    /// The spacing as Windows keeps one asked for: no nearer than the
    /// icons are wide and high (SM_CXICON, SM_CYICON: a spacing of 10 x
    /// 20 set is 32 x 32, lv1066.c round lv1201).
    fn kept(spacing: i32, icon: i32) -> i32 {
        spacing.max(icon)
    }

    fn set_spacing(&mut self, spacing: (i32, i32)) {
        self.spacing = (Self::kept(spacing.0, ICON_SIZE), Self::kept(spacing.1, ICON_SIZE));
    }
}

/// SM_CXICON and SM_CYICON.
pub const ICON_SIZE: i32 = 32;

/// The system's icon metrics as they are now (Windows' own at the
/// process's DPI until a program sets others).
pub fn icon_metrics(gui: &GuiState) -> IconMetrics {
    gui.ext.find::<IconMetrics>().cloned().unwrap_or_else(|| IconMetrics::at_dpi(crate::win32::dpi::process(gui).dpi()))
}

/// A LOGFONTA's 60 bytes with its height at `dpi` (it is at 96).
pub fn scaled_logfont(font: &[u8], dpi: u32) -> Vec<u8> {
    let mut font = font.to_vec();
    if font.len() >= 4 {
        let height = i32::from_le_bytes([font[0], font[1], font[2], font[3]]);
        font[..4].copy_from_slice(&crate::win32::dpi::scale(height, dpi).to_le_bytes());
    }
    font
}

/// The icon title font as it is now: the font of a list view that was
/// given none.
pub fn icon_title_font(gui: &GuiState) -> crate::win32::gdi::LogFont {
    let bytes = icon_metrics(gui).font;
    let v = |i: usize| i32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let face = &bytes[28..60];
    let end = face.iter().position(|&b| b == 0).unwrap_or(32);
    crate::win32::gdi::LogFont {
        height: v(0),
        width: v(4),
        escapement: v(8),
        weight: v(16),
        italic: bytes[20] != 0,
        underline: bytes[21] != 0,
        strike: bytes[22] != 0,
        charset: bytes[23],
        pitch: bytes[27],
        quality: bytes[26],
        orientation: v(12),
        out_precision: bytes[24],
        clip_precision: bytes[25],
        face: face[..end].to_vec(),
    }
}

/// SystemParametersInfoA's icon actions: Some(answer) for one of them.
/// ICONMETRICSA must say its own size (cbSize), as on Windows.
pub(super) fn icon_parameter(gui: &mut GuiState, memory: &mut dyn GuestMemory, action: u32, value: u32, data: u64) -> Option<u32> {
    // (`data`, pvParam, whole: a 64-bit program's may be above 4 GiB, #2375.)
    use crate::win32::GuestMemoryAt;
    if !matches!(action, SPI_ICONHORIZONTALSPACING | SPI_ICONVERTICALSPACING | SPI_GETICONTITLEWRAP | SPI_SETICONTITLEWRAP | SPI_GETICONTITLELOGFONT | SPI_SETICONTITLELOGFONT | SPI_GETICONMETRICS | SPI_SETICONMETRICS) {
        return None;
    }
    if gui.ext.find::<IconMetrics>().is_none() {
        *gui.ext.get_mut::<IconMetrics>() = icon_metrics(gui);
    }
    let metrics = gui.ext.get_mut::<IconMetrics>();
    Some(match action {
        // The spacing each way: pvParam takes the one there is, else
        // uiParam is the new one.
        SPI_ICONHORIZONTALSPACING | SPI_ICONVERTICALSPACING => {
            let across = action == SPI_ICONHORIZONTALSPACING;
            if data != 0 {
                let spacing = if across { metrics.spacing.0 } else { metrics.spacing.1 };
                u32::from(memory.write_u32_at(data, spacing as u32).is_some())
            } else {
                let spacing = if across { (value as i32, metrics.spacing.1) } else { (metrics.spacing.0, value as i32) };
                metrics.set_spacing(spacing);
                1
            }
        }
        SPI_GETICONTITLEWRAP => u32::from(data != 0 && memory.write_u32_at(data, u32::from(metrics.wrap)).is_some()),
        SPI_SETICONTITLEWRAP => {
            metrics.wrap = value != 0;
            1
        }
        SPI_GETICONTITLELOGFONT => u32::from(data != 0 && memory.write_bytes_at(data, &metrics.font).is_some()),
        SPI_SETICONTITLELOGFONT => match memory.read_bytes_at(data, 60) {
            Some(font) if data != 0 => {
                metrics.font = font;
                1
            }
            _ => 0,
        },
        SPI_GETICONMETRICS => {
            if data == 0 || memory.read_u32_at(data) != Some(ICONMETRICS_SIZE) {
                return Some(0);
            }
            let mut bytes = Vec::with_capacity(ICONMETRICS_SIZE as usize);
            for number in [ICONMETRICS_SIZE as i32, metrics.spacing.0, metrics.spacing.1, i32::from(metrics.wrap)] {
                bytes.extend_from_slice(&number.to_le_bytes());
            }
            bytes.extend_from_slice(&metrics.font);
            u32::from(memory.write_bytes_at(data, &bytes).is_some())
        }
        _ => {
            if data == 0 || memory.read_u32_at(data) != Some(ICONMETRICS_SIZE) {
                return Some(0);
            }
            let Some(bytes) = memory.read_bytes_at(data, ICONMETRICS_SIZE as usize) else { return Some(0) };
            let number = |at: usize| i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
            metrics.set_spacing((number(4), number(8)));
            metrics.wrap = number(12) != 0;
            metrics.font = bytes[16..].to_vec();
            1
        }
    })
}
