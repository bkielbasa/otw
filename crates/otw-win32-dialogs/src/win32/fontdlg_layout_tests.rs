//! The Font dialog's layout against Windows' (#2466): each control's id,
//! class, place, size and style as `testdata/font2466-windows.txt` has
//! them (96 DPI), the controls Flags show, and the dialog drawn: the
//! sample in the font and colour chosen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::tests::{arial, case, context, flags_of, kept_line, Memory};
use super::*;
use crate::win32::fontdlg_build::{made_style, CLIENT};

/// A kept "control ID: class=C style=S ex=E at=X,Y size=WxH enabled=N".
#[derive(Debug, PartialEq, Eq)]
struct Control {
    id: u32,
    class: String,
    style: u32,
    at: (i32, i32),
    size: (i32, i32),
    enabled: bool,
}

fn kept_controls(name: &str) -> Vec<Control> {
    let pair = |text: &str, by: char| {
        let (a, b) = text.split_once(by).unwrap();
        (a.parse().unwrap(), b.parse().unwrap())
    };
    case(name)
        .into_iter()
        .filter(|line| line.starts_with("control ") && line.contains(": class="))
        .map(|line| {
            let field = |key: &str| line.split(key).nth(1).unwrap().split(' ').next().unwrap();
            Control {
                id: u32::from_str_radix(line[8..].split(':').next().unwrap(), 16).unwrap(),
                class: field("class=").to_string(),
                style: u32::from_str_radix(field("style="), 16).unwrap(),
                at: pair(field("at="), ','),
                size: pair(field("size="), 'x'),
                enabled: field("enabled=") == "1",
            }
        })
        .collect()
}

const WS_VISIBLE: u32 = 0x1000_0000;
const WS_DISABLED: u32 = 0x0800_0000;

/// OTW's control `id` in Windows' terms. A drop-down combo box's height
/// is its field's (20 on Windows; OTW's own field).
fn ours(ctx: &ApiContext, dialog: u32, id: u32) -> Control {
    let shared = ctx.shared.borrow();
    let w = shared.gui.window(controls::dialog_item_of(ctx, dialog, id)).unwrap_or_else(|| panic!("no control {id:x}"));
    let state = if w.visible { WS_VISIBLE } else { 0 } | if w.disabled { WS_DISABLED } else { 0 };
    Control { id, class: w.class.clone(), style: (w.style & !(WS_VISIBLE | WS_DISABLED)) | state, at: (w.x, w.y), size: (w.width, w.height), enabled: !w.disabled }
}

fn same_controls(ctx: &ApiContext, dialog: u32, name: &str) {
    let kept = kept_controls(name);
    assert!(!kept.is_empty());
    for mut windows in kept {
        let mut otw = ours(ctx, dialog, windows.id);
        windows.style = made_style(&windows.class, windows.style);
        if windows.id == STC5 {
            // (OTW's stc5 shows the sample.)
            windows.style |= WS_VISIBLE;
        }
        if [CMB4, CMB5].contains(&windows.id) {
            assert!((18..=24).contains(&otw.size.1), "{name}: a drop-down's field, {otw:?}");
            otw.size.1 = windows.size.1;
        }
        otw.class = otw.class.to_lowercase();
        windows.class = windows.class.to_lowercase();
        assert_eq!(otw, windows, "{name}");
    }
}

/// The dialog and its twenty controls where Windows has them; the
/// effects, Apply and Help hidden and disabled until Flags ask.
#[test]
fn the_controls_are_where_windows_has_them() {
    let ctx = context();
    let mut m = Memory::new();
    let request = |name: &str| Request { wide: true, flags: flags_of(name), font: Some(Font { underline: 1, strike: 1, ..arial(-16, 400, 0) }), colour: 0xFF, ..Request::default() };
    let dialog = open(&ctx, &mut m, &request("hookonly"), 0).unwrap();
    assert_eq!(kept_controls("hookonly").len(), 20);
    same_controls(&ctx, dialog, "hookonly");
    {
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(dialog).unwrap();
        assert!(kept_line("hookonly", "dialog: class=").starts_with("dialog: class=#32770 style=94c800c4 ex=00010101 "));
        assert_eq!((w.class.as_str(), w.style & 0x80C8_00C4, w.ex_style & 0x0001_0101), ("#32770", 0x80C8_00C4, 0x0001_0101));
        assert_eq!(w.title, "Font");
        let (l, t, r, b) = user::frame_metrics(&shared.gui).nc_insets_for(w.style, w.ex_style, false);
        assert_eq!(format!("dialog: client={}x{}", w.width - l - r, w.height - t - b), kept_line("hookonly", "dialog: client=").split(" base=").next().unwrap());
        assert_eq!((w.width - l - r, w.height - t - b), CLIENT);
        // On the screen, whole.
        assert!(w.x >= 0 && w.y >= 0 && w.x + w.width <= 1024 && w.y + w.height <= 768);
    }
    // IDOK is the default button ("defid=534b0001").
    assert!(kept_line("hookonly", "dialog: focus=").ends_with("defid=534b0001 owner=0"));
    assert_eq!(user::send(&ctx, &mut m, dialog, 0x0400, 0, 0), 0x534B_0001);
    // No control over another, but a group box around its own.
    let places: Vec<Control> = kept_controls("hookonly").iter().map(|c| ours(&ctx, dialog, c.id)).collect();
    for (i, a) in places.iter().enumerate() {
        assert!(a.at.0 >= 0 && a.at.1 >= 0 && a.at.0 + a.size.0 <= CLIENT.0 && a.at.1 + a.size.1 <= CLIENT.1, "{a:?} inside the dialog");
        for b in &places[i + 1..] {
            let apart = a.at.0 + a.size.0 <= b.at.0 || b.at.0 + b.size.0 <= a.at.0 || a.at.1 + a.size.1 <= b.at.1 || b.at.1 + b.size.1 <= a.at.1;
            let group = [a.id, b.id].iter().any(|id| [0x430, 0x431].contains(id));
            assert!(apart || group, "{a:?} over {b:?}");
        }
    }
    finish(&ctx, dialog);

    for name in ["effects", "apply", "help"] {
        let dialog = open(&ctx, &mut m, &request(name), 0).unwrap();
        same_controls(&ctx, dialog, name);
        if name == "effects" {
            // Strikeout and Underline as the LOGFONT has them.
            for id in [CHX1, CHX2] {
                assert_eq!(format!("control {id:x} button: check={}", user::send(&ctx, &mut m, controls::dialog_item_of(&ctx, dialog, id), 0x00F0, 0, 0)), format!("control {id:x} button: check=1"));
                assert!(case(name).contains(&format!("control {id:x} button: check=1").as_str()));
            }
        }
        finish(&ctx, dialog);
    }
}

/// The dialog drawn: the sample is in the face, size and style chosen
/// (its font the control's) and, with CF_EFFECTS, in the colour chosen.
#[test]
fn the_sample_is_drawn_in_the_font_and_colour_chosen() {
    let ctx = context();
    let mut m = Memory::new();
    let request = Request { wide: true, flags: flags_of("effects"), font: Some(arial(-32, 700, 1)), colour: 0xFF, ..Request::default() };
    let dialog = open(&ctx, &mut m, &request, 0).unwrap();
    let sample = controls::dialog_item_of(&ctx, dialog, STC5);
    let font_of = |ctx: &ApiContext| {
        let shared = ctx.shared.borrow();
        let handle = shared.gui.window(sample).unwrap().font;
        match shared.gdi.objects.get(&handle) {
            Some(GdiObject::Font(font)) => (unicode::ansi_to_string(&font.face), font.height, font.weight, font.italic, font.strike),
            other => panic!("the sample's font: {other:?}"),
        }
    };
    assert_eq!(font_of(&ctx), ("Arial".to_string(), -32, 700, true, false));
    // Courier New, Regular, 12, struck out.
    let pick = |m: &mut Memory, id: u32, index: usize| {
        let hwnd = controls::dialog_item_of(&ctx, dialog, id);
        user::send(&ctx, m, hwnd, 0x014E, index as u32, 0);
        user::send(&ctx, m, dialog, 0x0111, (1 << 16) | id, hwnd);
    };
    let faces = controls::list_of(&ctx, controls::dialog_item_of(&ctx, dialog, CMB1));
    let courier = ctx.shared.borrow().gui.window(faces).unwrap().control.items.iter().position(|item| item.0 == b"Courier New").unwrap();
    pick(&mut m, CMB1, courier);
    pick(&mut m, CMB2, 0);
    pick(&mut m, CMB3, 4);
    let strikeout = controls::dialog_item_of(&ctx, dialog, CHX1);
    user::send(&ctx, &mut m, strikeout, 0x00F1, 1, 0);
    user::send(&ctx, &mut m, dialog, 0x0111, CHX1, strikeout);
    assert_eq!(font_of(&ctx), ("Courier New".to_string(), -16, 400, false, true));
    assert_eq!(ctx.shared.borrow().gdi.objects.values().filter(|object| matches!(object, GdiObject::Font(font) if font.strike)).count(), 1, "the sample's earlier fonts are gone");

    // The sample's text colour: red, then Navy.
    let hdc = crate::win32::gdi::dispatch(&ctx, &mut m, &crate::kernel::pe::ImportName::ByName("CreateCompatibleDC".into()), &[0]).unwrap().value;
    let colour = |m: &mut Memory| {
        user::send(&ctx, m, dialog, 0x0138, hdc, sample);
        ctx.shared.borrow().gdi.dcs.get(&hdc).unwrap().attrs.text_color
    };
    assert_eq!(colour(&mut m), 0x0000FF);
    pick(&mut m, CMB4, 4);
    assert_eq!(colour(&mut m), 0x80_0000);
    // (Another static's is not.)
    user::send(&ctx, &mut m, dialog, 0x0138, hdc, controls::dialog_item_of(&ctx, dialog, 0x440));
    let label = ctx.shared.borrow().gdi.dcs.get(&hdc).unwrap().attrs.text_color;
    assert_ne!(label, 0x80_0000);

    // Drawn: the dialog and every control paint, and the sample's
    // pixels are Navy's (no other control has that colour).
    pick(&mut m, CMB3, 13);
    user::show_window(&ctx, &mut m, dialog, 5);
    let windows: Vec<u32> = std::iter::once(dialog).chain(user::children(&ctx.shared.borrow().gui, dialog)).collect();
    for hwnd in windows {
        user::update_window(&ctx, &mut m, hwnd);
    }
    let shared = ctx.shared.borrow();
    let surface = shared.gdi.surfaces.get(&dialog).expect("the dialog's surface");
    // The sample's place in the window: stc5's, 177,180 150 x 37 of the
    // client area.
    let (l, t, _, _) = user::frame_metrics(&shared.gui).nc_insets_for(0x80C8_00C4, 0x0001_0101, false);
    let mut navy = 0;
    for y in 180..217 {
        for x in 177..327 {
            navy += usize::from(surface.get(x + l, y + t).is_some_and(|pixel| pixel & 0xFF_FFFF == 0x00_0080));
        }
    }
    assert!(navy > 20, "the sample drawn in Navy: {navy} pixels");
    assert_eq!(surface.pixels.iter().filter(|pixel| **pixel & 0xFF_FFFF == 0x00_0080).count(), navy, "and nothing else");
}
