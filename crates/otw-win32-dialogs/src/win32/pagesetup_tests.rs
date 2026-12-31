//! Page Setup against what Windows' answered (#2643), for a 32-bit
//! program and a 64-bit one with all it has above 4 GiB. (The probe ran
//! where inches are the measure and Letter the paper: the tests ask for
//! both.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gdi::printer;
use crate::win32::printdlg::testing::{call, case, context, kept, kept_controls, keys, owner, Memory};

const PSD: u64 = 0x1_0000;
const WIDTHS: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];
const LETTER: Page = Page { paper: printer::DMPAPER_LETTER, landscape: false };

type Act = fn(&ApiContext, &mut Memory, u32);

fn set_up(ctx: &ApiContext, m: &mut Memory, flags: u32) -> View {
    let x64 = m.ptr_size() == 8;
    let owner = owner(ctx, m);
    let view = View::new_at(m, &PAGESETUPDLG, m.at(PSD));
    let hook = m.hook();
    for (index, value) in [(0, if x64 { 128 } else { 84 }), (1, owner), (4, flags)] {
        view.set(m, index, value);
    }
    view.set_wide(m, 17, hook);
    view
}

fn set_rect(m: &mut Memory, view: &View, at: usize, rect: Margins) {
    for (index, value) in rect.into_iter().enumerate() {
        view.set(m, at + index, value as u32);
    }
}

fn out(m: &mut Memory, view: &View) -> String {
    let mut n = |index: usize| view.get32(m, index);
    let flags = n(4) & !PSD_ENABLEPAGESETUPHOOK;
    format!("flags={flags:x} paper={}x{} min={},{},{},{} margin={},{},{},{}", n(5), n(6), n(7), n(8), n(9), n(10), n(11), n(12), n(13), n(14))
}

/// Errors, and PSD_RETURNDEFAULT's paper and margins.
#[test]
fn page_setup_answers_without_a_dialog_as_windows_does() {
    for (x64, wide) in WIDTHS {
        for name in [
            "ps-null", "ps-size-less", "ps-size-more", "ps-default-mm", "ps-default-in", "ps-default-margins", "ps-default-noowner", "ps-default-devmode", "ps-nohook", "ps-nopainthook",
            "ps-belowmin", "ps-widemargins",
        ] {
            let ctx = context(x64);
            let mut m = Memory::new(&ctx, x64);
            let flags = PSD_RETURNDEFAULT
                | match name {
                    "ps-default-mm" => PSD_INHUNDREDTHSOFMILLIMETERS,
                    "ps-default-in" | "ps-default-noowner" | "ps-size-less" | "ps-size-more" => PSD_INTHOUSANDTHSOFINCHES,
                    "ps-default-margins" | "ps-widemargins" => PSD_INTHOUSANDTHSOFINCHES | PSD_MARGINS,
                    "ps-belowmin" => PSD_INTHOUSANDTHSOFINCHES | PSD_MARGINS | PSD_MINMARGINS,
                    "ps-nohook" => PSD_ENABLEPAGESETUPHOOK,
                    "ps-nopainthook" => PSD_ENABLEPAGEPAINTHOOK,
                    _ => 0,
                };
            let view = set_up(&ctx, &mut m, flags);
            let size = view.get32(&mut m, 0);
            match name {
                "ps-size-less" => view.set(&mut m, 0, size - 1),
                "ps-size-more" => view.set(&mut m, 0, size + 1),
                "ps-default-noowner" => view.set(&mut m, 1, 0),
                "ps-default-devmode" => view.set(&mut m, 2, 0x1234),
                "ps-nohook" => view.set_wide(&mut m, 17, 0),
                "ps-default-margins" => set_rect(&mut m, &view, MARGIN_AT, [1000, 1100, 1200, 1300]),
                "ps-belowmin" => {
                    set_rect(&mut m, &view, MIN_MARGIN_AT, [5000, 0, 0, 0]);
                    set_rect(&mut m, &view, MARGIN_AT, [1000, 1100, 1200, 1300]);
                }
                "ps-widemargins" => set_rect(&mut m, &view, MARGIN_AT, [9000, 1100, 9000, 1300]),
                _ => {}
            }
            let at = if name == "ps-null" { 0 } else { m.at(PSD) };
            let (answer, error) = call(&ctx, &mut m, if wide { "PageSetupDlgW" } else { "PageSetupDlgA" }, at);
            assert_eq!(format!("{answer} error={error:x}"), kept(name, "answer "), "{name} x64={x64} wide={wide}");
            if answer == 1 {
                // (OTW's printer comes with A4.)
                let (a4, letter) = if name == "ps-default-mm" { ("21000x29700", "21590x27940") } else { ("8268x11693", "8500x11000") };
                let windows = kept(name, "out: ").replace(letter, a4).replace("flags=6 ", "flags=406 ");
                let windows = if name == "ps-widemargins" { windows.replace("4123", "4007") } else { windows };
                assert_eq!(out(&mut m, &view), windows, "{name} x64={x64} wide={wide}");
                assert!(view.get32(&mut m, 2) != 0 && view.get32(&mut m, 3) != 0);
            }
            m.low_halves_untouched();
        }
    }
}

/// With neither unit asked for the locale says which, and Flags tells.
#[test]
fn the_locale_says_which_unit() {
    let ctx = context(false);
    let mut m = Memory::new(&ctx, false);
    let view = set_up(&ctx, &mut m, PSD_RETURNDEFAULT);
    let metric = locale_is_metric(&ctx, &mut m);
    let at = m.at(PSD);
    assert_eq!(call(&ctx, &mut m, "PageSetupDlgW", at), (1, 0));
    assert_eq!(kept("ps-default", "out: ").split(' ').next(), Some("flags=404"), "inches there");
    let (flags, margin) = if metric { (0x408, 2500) } else { (0x404, 1000) };
    assert_eq!((view.get32(&mut m, 4), view.get32(&mut m, MARGIN_AT)), (flags, margin));
}

/// The controls have Windows' ids and places. (OTW has no shadow under
/// the sample; its labels are a little narrower than Windows', and Help
/// is where Windows shows it.)
#[test]
fn the_controls_are_where_windows_has_them() {
    assert!(kept("psdlg-cancel", "dialog: ").starts_with(&format!("client={}x{} ", CLIENT.0, CLIENT.1)));
    for control in kept_controls("psdlg-cancel") {
        if matches!(control.id, 0x439 | 0x43A | PSH_HELP) {
            continue;
        }
        let ours = CONTROLS.iter().find(|c| c.0 == control.id).unwrap_or_else(|| panic!("no control {:x}", control.id));
        assert_eq!((ours.1, ours.4 .0, ours.4 .1), (control.class, control.rect.0, control.rect.1), "{:x}", control.id);
    }
}

/// The dialog with a Letter DEVMODE, its hook doing `act`, then Enter.
fn chosen(x64: bool, wide: bool, flags: u32, page: Page, rects: (Margins, Margins), act: Act, then: &str) -> (String, (u32, u32), Page) {
    let ctx = context(x64);
    let mut m = Memory::new(&ctx, x64);
    let view = set_up(&ctx, &mut m, flags | PSD_ENABLEPAGESETUPHOOK);
    let (mode, _) = give_blocks(&ctx, &mut m, (0, 0), wide, page, false).unwrap();
    view.set(&mut m, 2, mode);
    set_rect(&mut m, &view, MIN_MARGIN_AT, rects.0);
    set_rect(&mut m, &view, MARGIN_AT, rects.1);
    let inner = ctx.clone();
    m.calls = Some(Box::new(move |m: &mut Memory, func, args| {
        if m.is_hook(func) && args[1] == 0x110 {
            assert_eq!((args[2] as u32, args[3]), (item(&inner, args[0] as u32, CMB2), m.at(PSD)));
            act(&inner, m, args[0] as u32);
        }
        0
    }));
    keys(&ctx, then);
    let at = m.at(PSD);
    let answer = call(&ctx, &mut m, if wide { "PageSetupDlgW" } else { "PageSetupDlgA" }, at);
    m.low_halves_untouched();
    let mode = view.get32(&mut m, 2);
    let page = page_of(&ctx, &mut m, mode, wide).0;
    (out(&mut m, &view), answer, page)
}

fn click(ctx: &ApiContext, m: &mut Memory, dialog: u32, id: u32) {
    for radio in [RAD1, RAD2] {
        check(ctx, m, dialog, radio, radio == id);
    }
    user::send(ctx, m, dialog, WM_COMMAND, id, item(ctx, dialog, id));
}

const GIVEN: Margins = [1000, 1100, 1200, 1300];
const INCHES: u32 = PSD_INTHOUSANDTHSOFINCHES;

/// What OK writes, case by case as the probe pressed it.
#[test]
fn ok_writes_what_windows_writes() {
    let landscape = Page { landscape: true, ..LETTER };
    let none: Act = |_, _, _| {};
    let cases: [(&str, u32, Page, (Margins, Margins), Act); 7] = [
        ("psdlg-ok", INCHES, LETTER, ([0; 4], [0; 4]), none),
        ("psdlg-turn", INCHES | PSD_MARGINS, LETTER, ([0; 4], GIVEN), |ctx, m, dialog| click(ctx, m, dialog, RAD2)),
        ("psdlg-edit", INCHES | PSD_MARGINS, LETTER, ([0; 4], GIVEN), |ctx, _, dialog| {
            assert_eq!(text_of(ctx, dialog, EDGES[1]), "1.1");
            set_text(ctx, dialog, EDGES[0], "2");
            set_text(ctx, dialog, EDGES[2], "0.5");
        }),
        ("psdlg-bad", INCHES | PSD_MARGINS, LETTER, ([0; 4], GIVEN), |ctx, _, dialog| set_text(ctx, dialog, EDGES[0], "x")),
        ("psdlg-mm", PSD_INHUNDREDTHSOFMILLIMETERS | PSD_MARGINS, LETTER, ([0; 4], [2500; 4]), |ctx, _, dialog| {
            assert_eq!(text_of(ctx, dialog, EDGES[0]), "25");
            set_text(ctx, dialog, EDGES[3], "10.5");
        }),
        ("psdlg-devmode", INCHES, landscape, ([0; 4], [0; 4]), none),
        ("psdlg-min", INCHES | PSD_MARGINS | PSD_MINMARGINS, LETTER, ([500, 600, 700, 800], GIVEN), none),
    ];
    for (x64, wide) in WIDTHS {
        for (name, flags, page, rects, act) in cases {
            let (out, (answer, error), after) = chosen(x64, wide, flags, page, rects, act, "\n");
            assert_eq!(format!("{answer} error={error:x}"), kept(name, "answer "), "{name}");
            assert_eq!(out, kept(name, "out: "), "{name} x64={x64} wide={wide}");
            assert_eq!(after.landscape, name == "psdlg-turn" || name == "psdlg-devmode", "{name}");
        }
    }
}

/// Cancel writes nothing; margins with no page left are said and the
/// dialog stays; another paper is the DEVMODE's.
#[test]
fn cancel_wide_margins_and_another_paper() {
    assert!(case("psdlg-cancel").contains(&"answer 0 error=0"));
    let (out, answer, _) = chosen(true, true, INCHES, LETTER, ([0; 4], [0; 4]), |ctx, m, dialog| click(ctx, m, dialog, RAD2), "\x1b");
    assert_eq!((out.as_str(), answer), ("flags=4 paper=0x0 min=0,0,0,0 margin=0,0,0,0", (0, 0)));
    let (_, answer, _) = chosen(true, true, INCHES, LETTER, ([0; 4], [0; 4]), |ctx, _, dialog| set_text(ctx, dialog, EDGES[0], "9"), "\n\n\x1b");
    assert_eq!(answer, (0, 0));
    let pick: Act = |ctx, m, dialog| {
        let papers = item(ctx, dialog, CMB2);
        user::send(ctx, m, papers, 0x14E, 4, 0);
        user::send(ctx, m, dialog, WM_COMMAND, CBN_SELCHANGE << 16 | CMB2, papers);
    };
    let (out, _, page) = chosen(false, false, PSD_INHUNDREDTHSOFMILLIMETERS, LETTER, ([0; 4], [0; 4]), pick, "\n");
    assert_eq!(page.paper, PAPERS[4]);
    assert!(out.contains(" paper=14800x21000 "), "{out}");
}

/// Turned and turned back the margins are as they were.
#[test]
fn margins_turn_with_the_page() {
    let mut setup = Setup { page: LETTER, metric: false, margins: GIVEN };
    setup.turn(true);
    assert_eq!((setup.margins, setup.paper()), ([1300, 1000, 1100, 1200], (11000, 8500)));
    setup.turn(true);
    assert_eq!(setup.margins, [1300, 1000, 1100, 1200]);
    setup.turn(false);
    assert_eq!(setup.margins, GIVEN);
}

#[test]
fn margins_are_shown_with_no_zeros_at_the_end() {
    for (value, metric, text) in [(1000, false, "1"), (1100, false, "1.1"), (5, false, "0.005"), (2500, true, "25"), (1050, true, "10.5"), (0, true, "0")] {
        assert_eq!(margin_text(value, metric), text);
        assert_eq!(parse_margin(text, metric), value);
    }
    assert_eq!([" 1,5 ", "x", "-1", "", ".25"].map(|text| parse_margin(text, false)), [1500, 0, 0, 0, 250]);
}

/// The Print dialog's Properties: the page alone, its margins off.
#[test]
fn ask_page_gives_the_page_or_none() {
    let ctx = context(true);
    let mut m = Memory::new(&ctx, true);
    keys(&ctx, "\n");
    assert_eq!(ask_page(&ctx, &mut m, 0, LETTER), Some(LETTER));
    keys(&ctx, "\x1b");
    assert_eq!(ask_page(&ctx, &mut m, 0, LETTER), None);
}
