//! Tests of the system's icon metrics.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const DATA: u32 = 0x2000;

fn spi_a(ctx: &ApiContext, memory: &mut dyn GuestMemory, action: u32, value: u32, data: u32) -> u32 {
    dispatch(ctx, memory, &ImportName::ByName("SystemParametersInfoA".into()), &[action, value, data, 0], 0).unwrap().value
}

fn spi_w(ctx: &ApiContext, memory: &mut dyn GuestMemory, action: u32, value: u32, data: u32) -> u32 {
    crate::win32::unicode::dispatch(ctx, memory, "USER32.dll", "SystemParametersInfoW", &[action, value, data, 0], 0).unwrap().value
}

fn metric(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: u32) -> i32 {
    dispatch(ctx, memory, &ImportName::ByName("GetSystemMetrics".into()), &[index], 0).unwrap().value as i32
}

/// ICONMETRICSW at `DATA` as lv1066.c prints it: spacing, wrap, the
/// font's face and height.
fn metrics_w(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> (i32, i32, i32, String, i32) {
    memory.write_bytes(DATA, &[0xAA; 108]).unwrap();
    memory.write_u32(DATA, 108).unwrap();
    assert_eq!(spi_w(ctx, memory, 0x2D, 108, DATA), 1, "SPI_GETICONMETRICS");
    let bytes = memory.read_bytes(DATA, 108).unwrap();
    let number = |at: usize| i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    assert_eq!(number(0), 108, "cbSize");
    let face: Vec<u16> = bytes[44..108].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&unit| unit != 0).collect();
    (number(4), number(8), number(12), String::from_utf16(&face).unwrap(), number(16))
}

/// Set ICONMETRICSW: spacing, wrap, the font's face and height.
fn set_metrics_w(ctx: &ApiContext, memory: &mut dyn GuestMemory, spacing: (i32, i32), wrap: i32, face: &str, height: i32) -> u32 {
    let mut bytes = Vec::new();
    for number in [108, spacing.0, spacing.1, wrap, height, 0, 0, 0, 400, 0, 0] {
        bytes.extend_from_slice(&(number as i32).to_le_bytes());
    }
    for unit in face.encode_utf16().chain(core::iter::repeat(0)).take(32) {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    assert_eq!(bytes.len(), 108);
    memory.write_bytes(DATA, &bytes).unwrap();
    spi_w(ctx, memory, 0x2E, 108, DATA)
}

/// #1201: the icon metrics are Windows 10's until a program sets
/// others, and SM_CXICONSPACING and SM_CYICONSPACING, SPI_GETICONMETRICS
/// and SPI_GETICONTITLELOGFONT answer what was set. The lines are
/// Windows Server 2025's and 2022's (`scripts/windows-oracle/lv1066.c`
/// round lv1201, run 50833985995, kept in the list view's
/// `testdata/lv1201-windows.txt`): as found; after SPI_SETICONMETRICS
/// of 90 x 100 (G1), of the font Arial -20 (G2), of 10 x 20 (G3), of
/// no title wrap (G5); and after SPI_ICONHORIZONTALSPACING of 90 and
/// SPI_ICONVERTICALSPACING of 100 (G4), which answer 1 and then give
/// "90 x 100" back.
#[test]
fn the_icon_metrics_are_windows_and_a_program_may_set_them() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let memory = &mut memory;
    let found = (75, 75, 1, "Segoe UI".to_string(), -12);
    // "system as found: SM_CXICONSPACING 75 SM_CYICONSPACING 75
    // SM_CXICON 32 SM_CYICON 32 SM_CXSMICON 16, icon metrics 75 x 75
    // wrap 1 font 'Segoe UI' -12"
    assert_eq!([38, 39, 11, 12, 49].map(|index| metric(&ctx, memory, index)), [75, 75, 32, 32, 16]);
    assert_eq!(metrics_w(&ctx, memory), found);
    // "system G1: SM_CXICONSPACING 90 SM_CYICONSPACING 100 ..., icon
    // metrics 90 x 100 wrap 1 font 'Segoe UI' -12"
    assert_eq!(set_metrics_w(&ctx, memory, (90, 100), 1, "Segoe UI", -12), 1);
    assert_eq!((metric(&ctx, memory, 38), metric(&ctx, memory, 39), metric(&ctx, memory, 11)), (90, 100, 32));
    assert_eq!(metrics_w(&ctx, memory), (90, 100, 1, "Segoe UI".to_string(), -12));
    // "system G2: SM_CXICONSPACING 75 SM_CYICONSPACING 75 ..., icon
    // metrics 75 x 75 wrap 1 font 'Arial' -20" and "system title font
    // after G2: 'Arial' -20"
    assert_eq!(set_metrics_w(&ctx, memory, (75, 75), 1, "Arial", -20), 1);
    assert_eq!(metrics_w(&ctx, memory), (75, 75, 1, "Arial".to_string(), -20));
    assert_eq!(spi_w(&ctx, memory, 0x1F, 92, DATA), 1, "SPI_GETICONTITLELOGFONT");
    assert_eq!(memory.read_u32(DATA), Some(-20i32 as u32));
    assert_eq!(memory.read_bytes(DATA + 28, 10).unwrap(), [b'A', 0, b'r', 0, b'i', 0, b'a', 0, b'l', 0]);
    let font = icon_title_font(&ctx.shared.borrow().gui);
    assert_eq!((font.face.as_slice(), font.height, font.weight), (&b"Arial"[..], -20, 400));
    // "system G3: SM_CXICONSPACING 32 SM_CYICONSPACING 32 ..., icon
    // metrics 32 x 32 wrap 1 font 'Segoe UI' -12": no nearer than the
    // icons.
    assert_eq!(set_metrics_w(&ctx, memory, (10, 20), 1, "Segoe UI", -12), 1);
    assert_eq!((metric(&ctx, memory, 38), metric(&ctx, memory, 39)), (32, 32));
    assert_eq!(metrics_w(&ctx, memory), (32, 32, 1, "Segoe UI".to_string(), -12));
    // "system G5: ... icon metrics 75 x 75 wrap 0 font 'Segoe UI' -12"
    assert_eq!(set_metrics_w(&ctx, memory, (75, 75), 0, "Segoe UI", -12), 1);
    assert_eq!(metrics_w(&ctx, memory), (75, 75, 0, "Segoe UI".to_string(), -12));
    assert_eq!(set_metrics_w(&ctx, memory, (75, 75), 1, "Segoe UI", -12), 1);
    assert_eq!(metrics_w(&ctx, memory), found);
    // "system by the spacings' actions: answers 1 1, then 90 x 100" and
    // "system G4: SM_CXICONSPACING 90 SM_CYICONSPACING 100 ..., icon
    // metrics 90 x 100 wrap 1 font 'Segoe UI' -12"
    assert_eq!((spi_w(&ctx, memory, 0x0D, 90, 0), spi_w(&ctx, memory, 0x18, 100, 0)), (1, 1));
    assert_eq!((spi_a(&ctx, memory, 0x0D, 0, DATA), memory.read_u32(DATA)), (1, Some(90)));
    assert_eq!((spi_a(&ctx, memory, 0x18, 0, DATA), memory.read_u32(DATA)), (1, Some(100)));
    assert_eq!((metric(&ctx, memory, 38), metric(&ctx, memory, 39)), (90, 100));
    assert_eq!(metrics_w(&ctx, memory), (90, 100, 1, "Segoe UI".to_string(), -12));
}

/// ICONMETRICSA is 76 bytes and must say so, ICONMETRICSW 108; the
/// title font and wrap have actions of their own.
#[test]
fn the_icon_metrics_structure_says_its_size() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let memory = &mut memory;
    memory.write_bytes(DATA, &[0; 108]).unwrap();
    assert_eq!(spi_a(&ctx, memory, 0x2D, 76, DATA), 0, "no cbSize");
    assert_eq!(spi_w(&ctx, memory, 0x2D, 108, DATA), 0, "no cbSize");
    assert_eq!(spi_a(&ctx, memory, 0x2D, 76, 0), 0);
    memory.write_u32(DATA, 76).unwrap();
    assert_eq!(spi_w(&ctx, memory, 0x2D, 108, DATA), 0, "ICONMETRICSA's size in the W function");
    assert_eq!(spi_a(&ctx, memory, 0x2D, 76, DATA), 1);
    let bytes = memory.read_bytes(DATA, 76).unwrap();
    assert_eq!(bytes[..16], [76, 0, 0, 0, 75, 0, 0, 0, 75, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(bytes[16..20], (-12i32).to_le_bytes());
    assert_eq!(&bytes[44..53], b"Segoe UI\0");
    // The same back with another spacing and font.
    let mut set = bytes.clone();
    set[4] = 80;
    set[8] = 60;
    set[44..50].copy_from_slice(b"Arial\0");
    memory.write_bytes(DATA, &set).unwrap();
    assert_eq!(spi_a(&ctx, memory, 0x2E, 76, DATA), 1);
    let kept = icon_metrics(&ctx.shared.borrow().gui);
    assert_eq!((kept.spacing, kept.wrap), ((80, 60), true));
    assert_eq!(icon_title_font(&ctx.shared.borrow().gui).face, b"Arial");
    // SPI_SETICONTITLELOGFONT, SPI_GETICONTITLEWRAP, SPI_SETICONTITLEWRAP.
    let mut font = vec![0u8; 60];
    font[..4].copy_from_slice(&(-16i32).to_le_bytes());
    font[28..34].copy_from_slice(b"Tahoma");
    memory.write_bytes(DATA, &font).unwrap();
    assert_eq!(spi_a(&ctx, memory, 0x22, 60, DATA), 1);
    let font = icon_title_font(&ctx.shared.borrow().gui);
    assert_eq!((font.face.as_slice(), font.height), (&b"Tahoma"[..], -16));
    assert_eq!((spi_a(&ctx, memory, 0x19, 0, DATA), memory.read_u32(DATA)), (1, Some(1)));
    assert_eq!(spi_a(&ctx, memory, 0x1A, 0, 0), 1);
    assert_eq!((spi_a(&ctx, memory, 0x19, 0, DATA), memory.read_u32(DATA)), (1, Some(0)));
}
