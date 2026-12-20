//! Tests of where Windows puts a task dialog's parts and how wide it makes it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{EXPANDED, LONG, guests, round959_measure, units, windows_measure};

/// #907: the dialog's parts where Windows puts them (`taskdlg.c`,
/// run 50482663237, testdata/taskdialog-windows.txt; the texts as
/// wide as Windows measured them): the guest's dialog (dialog 7 of
/// the run: 350 x 171), with OK added (dialog 8: 426 wide, as the
/// row needs), and the plain ones.
#[test]
fn a_task_dialog_lays_its_parts_out_as_windows_does() {
    let at = |r: Rect| (r.left, r.top, r.width(), r.height());
    let plan = layout(&guests(), Shown { icon: true, ..Shown::default() }, &windows_measure);
    assert_eq!(plan.client, (350, 171));
    assert_eq!(plan.icon.map(at), Some((10, 10, 32, 32)));
    assert_eq!(plan.main.map(at), Some((52, 10, 288, 21)));
    assert_eq!(plan.content.map(at), Some((52, 46, 288, 15)));
    assert_eq!(plan.radios.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(62, 76, 268, 17), (62, 98, 268, 17)]);
    assert_eq!(plan.verification.map(at), Some((10, 140, 117, 20)));
    assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(158, 139, 79, 23), (243, 139, 97, 23)]);
    assert_eq!(plan.footer, None);
    let plan = layout(&Config { common: 0x1, ..guests() }, Shown { icon: true, ..Shown::default() }, &windows_measure);
    assert_eq!(plan.client, (426, 171), "10, the verification box 117, 22, the buttons 267, 10");
    assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(149, 139, 79, 23), (234, 139, 97, 23), (337, 139, 79, 23)]);
    assert_eq!(plan.radios[0].width(), 344);
    // A main instruction alone (dialog 0), with content (1), with a
    // long one over long content (2), and a footer (10).
    let plain = Config { main: units("The main instruction"), ..Config::default() };
    let plan = layout(&plain, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.main.map(at), plan.content), ((350, 102), Some((10, 10, 330, 21)), None));
    assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(272, 70, 68, 23)]);
    let content = Config { content: units("The content of the dialog."), ..plain.clone() };
    let plan = layout(&content, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.content.map(at)), ((350, 117), Some((10, 46, 330, 15))));
    let long = Config { main: units("A main instruction that is long enough"), content: units(LONG), ..Config::default() };
    let plan = layout(&long, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.main.map(at), plan.content.map(at)), ((350, 183), Some((10, 10, 330, 42)), Some((10, 67, 330, 60))));
    assert_eq!(plan.buttons[0].top, 151);
    let plan = layout(&Config { footer: units("The footer of the dialog."), ..content.clone() }, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.footer.map(at), plan.buttons[0].top), ((350, 152), Some((10, 128, 330, 15)), 85));
    // An icon beside long content (dialog 4), and beside content
    // that ends above its end (117: the panel ends 10 below it).
    let plan = layout(&Config { content: units(LONG), ..plain.clone() }, Shown { icon: true, ..Shown::default() }, &windows_measure);
    assert_eq!((plan.client, plan.content.map(at), plan.buttons[0].top), ((350, 162), Some((52, 46, 288, 60)), 130));
    let plan = layout(&Config { content: units("The content of the dialog."), ..Config::default() }, Shown { icon: true, ..Shown::default() }, &windows_measure);
    assert_eq!((plan.client, plan.content.map(at), plan.buttons[0].top), ((350, 93), Some((52, 15, 288, 15)), 61));
    // No main instruction (115), nothing at all (116).
    let plan = layout(&Config { content: units("The content of the dialog."), ..Config::default() }, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.content.map(at)), ((350, 86), Some((10, 15, 330, 15))));
    assert_eq!(layout(&Config::default(), Shown::default(), &windows_measure).client, (350, 71));
    // Radio buttons without content (112), cxWidth 250 (12), the six
    // common buttons (6) and four of the program's own (5).
    let plan = layout(&Config { radios: vec![(200, units("One")), (201, units("Two"))], ..plain.clone() }, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.buttons[0].top), ((350, 156), 124));
    assert_eq!(plan.radios.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(20, 61, 310, 17), (20, 83, 310, 17)]);
    let plan = layout(&Config { width: 250, content: units(LONG), ..plain.clone() }, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.content.map(at), at(plan.buttons[0])), ((500, 147), Some((10, 46, 480, 45)), (422, 115, 68, 23)));
    let plan = layout(&Config { common: 0x3F, content: units("The content of the dialog."), ..plain.clone() }, Shown::default(), &windows_measure);
    assert_eq!(plan.client, (504, 117));
    assert_eq!(plan.buttons.iter().map(|r| (r.left, r.width())).collect::<Vec<_>>(), [(32, 72), (110, 72), (188, 72), (266, 72), (344, 72), (422, 72)]);
    let own = vec![(100, units("A")), (101, units("The first")), (102, units("The second")), (103, units("A much longer label of a button"))];
    let plan = layout(&Config { buttons: own, ..plain }, Shown::default(), &windows_measure);
    assert_eq!(plan.client, (520, 102));
    assert_eq!(plan.buttons.iter().map(|r| (r.left, r.width())).collect::<Vec<_>>(), [(32, 79), (117, 79), (202, 97), (305, 205)]);
}

/// #907: the buttons' widths Windows gave labels of these widths
/// (`taskdlg.c`, runs 50481261240 and 50482663237: dialogs 0, 5, 6,
/// 8, 100 to 109, 121 and 122).
#[test]
fn buttons_nearly_as_wide_as_one_another_are_equally_wide() {
    assert_eq!(button_widths(&[16]), [68], "OK alone");
    assert_eq!(button_widths(&[8, 43, 61, 169]), [79, 79, 97, 205]);
    assert_eq!(button_widths(&[16, 17, 16, 27, 36, 29]), [72; 6]);
    assert_eq!(button_widths(&[43, 61, 16]), [79, 97, 79]);
    assert_eq!(button_widths(&[8, 43]), [79, 79]);
    assert_eq!(button_widths(&[8, 46]), [68, 82]);
    assert_eq!(button_widths(&[8, 64]), [68, 100]);
    assert_eq!(button_widths(&[8, 49, 58, 36]), [72, 94, 94, 72]);
    assert_eq!(button_widths(&[8, 52, 79, 36]), [72, 88, 115, 72]);
    assert_eq!(button_widths(&[43, 55]), [91, 91], "12 apart: alike");
    assert_eq!(button_widths(&[8, 43, 55]), [68, 91, 91], "from the widest down: the first is 23 from it");
}

/// #907: where Windows put dialogs on a 1024 x 720 work area, their
/// frames 8 wide and 31 high at the top (`taskdlg.c`, run
/// 50480684908): in the middle, up and left by the frame; over its
/// owner's window (40, 30, 300 x 200) the same, and not left of the
/// work area.
#[test]
fn a_task_dialog_is_placed_as_windows_places_it() {
    let work = Rect::new(0, 0, 1024, 720);
    assert_eq!(place(work, None, (366, 141), (8, 31)), (321, 258));
    assert_eq!(place(work, None, (366, 222), (8, 31)), (321, 218));
    assert_eq!(place(work, None, (536, 141), (8, 31)), (236, 258));
    assert_eq!(place(work, Some(Rect::new(40, 30, 340, 230)), (366, 141), (8, 31)), (0, 28));
}

/// #906: the expander, the progress bar, command links and the
/// footer's icon where Windows puts them (`taskdlg.c`, run
/// 50482663237, testdata/taskdialog-windows.txt: dialogs 11, 14, 15,
/// 17 to 20, 119, 120, 123 and 124; the texts as wide as Windows
/// measured them).
#[test]
fn a_task_dialogs_expander_progress_bar_links_and_footer_icon_are_where_windows_puts_them() {
    let at = |r: Rect| (r.left, r.top, r.width(), r.height());
    let open = Shown { open: true, ..Shown::default() };
    let plain = Config { main: units("The main instruction"), content: units("The content of the dialog."), ..Config::default() };
    // 14: expanded information, hidden and shown.
    let expands = Config { expanded: units(EXPANDED), ..plain.clone() };
    let plan = layout(&expands, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.expanded, plan.expander.map(at), at(plan.buttons[0])), ((350, 127), None, Some((10, 96, 91, 21)), (272, 95, 68, 23)));
    let plan = layout(&expands, open, &windows_measure);
    assert_eq!((plan.client, plan.expanded.map(at), plan.expander.map(at), at(plan.buttons[0])), ((350, 172), Some((10, 71, 330, 45)), Some((10, 141, 91, 21)), (272, 140, 68, 23)));
    // 17: its own labels, the wider of them and 29.
    let labelled = Config { collapsed_label: units("Open it"), expanded_label: units("Shut it"), ..expands.clone() };
    assert_eq!(layout(&labelled, Shown::default(), &windows_measure).expander.map(at), Some((10, 96, 68, 21)));
    assert_eq!(labelled.expander_labels(), (units("Open it"), units("Shut it")));
    assert_eq!(expands.expander_labels(), (units("See details"), units("Hide details")));
    // 15: TDF_EXPAND_FOOTER_AREA and a footer; 124: without one.
    let below = Config { flags: TDF_EXPAND_FOOTER_AREA, footer: units("The footer of the dialog."), ..expands.clone() };
    let plan = layout(&below, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.expanded, plan.expander.map(at), plan.footer.map(at), plan.buttons[0].top), ((350, 152), None, Some((10, 86, 91, 21)), Some((10, 128, 330, 15)), 85));
    let plan = layout(&below, open, &windows_measure);
    assert_eq!((plan.client, plan.expanded.map(at), plan.footer.map(at), plan.buttons[0].top), ((350, 217), Some((10, 163, 330, 45)), Some((10, 128, 330, 15)), 85));
    let plan = layout(&Config { footer: Vec::new(), ..below }, open, &windows_measure);
    assert_eq!((plan.client, plan.expanded.map(at), plan.expander.map(at)), ((350, 182), Some((10, 128, 330, 45)), Some((10, 86, 91, 21))));
    // 18: an expander and a verification box, OK and Cancel.
    let both = Config { verification: units("Do not ask again"), common: 0x9, ..expands.clone() };
    let plan = layout(&both, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.expander.map(at), plan.verification.map(at)), ((350, 145), Some((10, 95, 91, 21)), Some((10, 116, 117, 20))));
    assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(190, 95, 72, 23), (268, 95, 72, 23)]);
    let plan = layout(&both, open, &windows_measure);
    assert_eq!((plan.client, plan.expander.map(at), plan.verification.map(at), plan.buttons[0].top), ((350, 190), Some((10, 140, 91, 21)), Some((10, 161, 117, 20)), 140));
    // 123: shown as the dialog opens, above radio buttons.
    let radios = vec![(200, units("One")), (201, units("Two"))];
    let plan = layout(&Config { radios: radios.clone(), ..expands.clone() }, open, &windows_measure);
    assert_eq!((plan.client, plan.expanded.map(at), plan.expander.map(at), plan.buttons[0].top), ((350, 226), Some((10, 71, 330, 45)), Some((10, 195, 91, 21)), 194));
    assert_eq!(plan.radios.iter().map(|r| r.top).collect::<Vec<_>>(), [131, 153]);
    // 19: a progress bar; 20: one without content; 119: above radio
    // buttons.
    let plan = layout(&Config { flags: TDF_SHOW_PROGRESS_BAR, ..plain.clone() }, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.progress.map(at), plan.buttons[0].top), ((350, 142), Some((10, 76, 330, 15)), 110));
    let bare = Config { main: units("The main instruction"), ..Config::default() };
    let plan = layout(&Config { flags: TDF_SHOW_MARQUEE_PROGRESS_BAR, ..bare.clone() }, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.progress.map(at)), ((350, 127), Some((10, 61, 330, 15))));
    let plan = layout(&Config { flags: TDF_SHOW_PROGRESS_BAR, radios: radios.clone(), ..bare.clone() }, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.progress.map(at), plan.buttons[0].top), ((350, 181), Some((10, 61, 330, 15)), 149));
    assert_eq!(plan.radios.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(20, 86, 310, 17), (20, 108, 310, 17)]);
    // 120: an icon, a progress bar, radio buttons, two command links
    // (the first with a note of a line) and Cancel: 289 high, and so
    // 410 wide (`width_for_height`, #961, #992).
    let links = Config {
        flags: TDF_SHOW_PROGRESS_BAR | TDF_USE_COMMAND_LINKS,
        buttons: vec![(100, units("The first\nA note about the first.")), (101, units("The second"))],
        radios,
        common: 0x8,
        ..bare.clone()
    };
    assert!(links.links());
    assert_eq!(links.row_buttons().iter().map(|b| b.0).collect::<Vec<_>>(), [2], "the common buttons alone in the row");
    let plan = layout(&links, Shown { icon: true, ..Shown::default() }, &windows_measure);
    assert_eq!((plan.client, plan.progress.map(at)), ((410, 289), Some((52, 61, 348, 15))));
    assert_eq!(plan.radios.iter().map(|r| r.top).collect::<Vec<_>>(), [86, 108]);
    assert_eq!(plan.links.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(52, 140, 348, 57), (52, 197, 348, 41)]);
    assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(328, 257, 72, 23)]);
    // 23: command links alone: no row of buttons below them.
    let alone = Config { flags: TDF_USE_COMMAND_LINKS_NO_ICON, buttons: vec![(100, units("The second")), (101, units("A third"))], ..plain.clone() };
    let plan = layout(&alone, Shown::default(), &windows_measure);
    assert_eq!((plan.client, plan.buttons.len()), ((350, 168), 0));
    assert_eq!(plan.links.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(10, 76, 330, 41), (10, 117, 330, 41)]);
    // 11: a footer of four lines beside its icon.
    let footed = Config { footer: units(LONG), ..plain };
    let plan = layout(&footed, Shown { footer_icon: true, ..Shown::default() }, &windows_measure);
    assert_eq!((plan.client, plan.footer_icon.map(at), plan.footer.map(at)), ((350, 197), Some((12, 128, 16, 16)), Some((35, 128, 305, 60))));
}

/// #961: how wide Windows makes a dialog without cxWidth (`taskdlg.c`
/// round 959, runs 50496667160 and 50497380981,
/// testdata/taskdialog-widths-windows.txt): with TDF_SIZE_TO_CONTENT
/// as its text, with command links as the widest link, and as its
/// height laid out 556 wide asks (`width_for_height`, #992), its
/// texts broken again into the width that
/// gives; replayed for every dialog of the runs.
#[test]
fn a_task_dialog_is_as_wide_as_windows_makes_it() {
    let words = |n: usize| -> Vec<u16> { units(&vec!["nnnn"; n].join(" ")) };
    let lines = |n: usize, unit: &str| -> Vec<u16> { units(&vec![unit; n].join("\n")) };
    let named = |n: usize, name: &dyn Fn(usize) -> String, first: u32| -> Vec<(u32, Vec<u16>)> { (0..n).map(|k| (first + k as u32, units(&name(k)))).collect() };
    let config_of = |series: &str, n: usize| -> Option<(Config, Shown)> {
        let mut config = Config { main: units("The main instruction"), ..Config::default() };
        let mut shown = Shown { icon: series.contains("an icon"), ..Shown::default() };
        let radio_names = ["One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten", "Eleven", "Twelve"];
        let link_pair = |first: Vec<u16>| vec![(100, first), (101, units("The second"))];
        match series.trim_end_matches(", an icon").replace(", an icon,", ",").as_str() {
            // Run 50496667160 (dialog 950).
            "content of N words" | "TDF_SIZE_TO_CONTENT, content of N words" => {
                config.content = words(n);
                if series.starts_with("TDF_SIZE_TO_CONTENT") {
                    config.flags = TDF_SIZE_TO_CONTENT;
                }
            }
            "a main instruction of N words" => config.main = words(n),
            "command links, the first with a note of N words" | "command links without icons, the first with a note of N words" => {
                config.buttons = link_pair([units("The first\n"), words(n)].concat());
                config.content = units("The content of the dialog.");
                config.flags = if series.contains("without icons") { TDF_USE_COMMAND_LINKS_NO_ICON } else { TDF_USE_COMMAND_LINKS };
            }
            "command links, the first's title N words" => {
                config.buttons = link_pair(words(n));
                config.content = units("The content of the dialog.");
                config.flags = TDF_USE_COMMAND_LINKS;
            }
            "expanded by default, expanded information of N words" | "expanded by default, N words" => {
                config.content = units("The content of the dialog.");
                config.expanded = words(n);
                config.flags = TDF_EXPANDED_BY_DEFAULT;
                shown.open = true;
            }
            "N command links, no notes" => {
                config.buttons = named(n, &|k| format!("Link {}", k & 3), 100);
                config.flags = TDF_USE_COMMAND_LINKS;
            }
            // Run 50497380981 (part W).
            "N radio buttons" => config.radios = named(n, &|k| if n <= 12 && k < 12 { radio_names[k].to_string() } else { format!("R{k}") }, 200),
            "content of N lines of one letter" => config.content = lines(n, "n"),
            "a main instruction of N lines of one letter" => config.main = lines(n, "n"),
            "N command links" => {
                config.buttons = named(n, &|k| format!("R{k}"), 100);
                config.flags = TDF_USE_COMMAND_LINKS;
            }
            "content of N lines of 30 n" => config.content = lines(n, &"n".repeat(30)),
            "content of N lines of 12 n" => config.content = lines(n, &"n".repeat(12)),
            "a footer of N lines of one letter" => config.footer = lines(n, "n"),
            "content of N lines of one letter, no main instruction" => (config.main, config.content) = (Vec::new(), lines(n, "n")),
            "N radio buttons, content of 40 words" => (config.content, config.radios) = (words(40), named(n, &|k| format!("R{k}"), 200)),
            _ => return None,
        }
        Some((config, shown))
    };
    let (mut checked, mut header) = (0, None::<(String, usize)>);
    for line in include_str!("../testdata/taskdialog-widths-windows.txt").lines() {
        // "r959 dialog 950, SERIES, N n, the text W wide (flags F):" then " opened: client W x H";
        // "r959 w SERIES, N n: client W x H".
        let (series, n, client) = if let Some(rest) = line.strip_prefix("r959 dialog 950, ") {
            let (series, rest) = rest.split_once(", N ").unwrap();
            header = Some((series.to_string(), rest.split(',').next().unwrap().parse().unwrap()));
            continue;
        } else if let Some(client) = line.strip_prefix(" opened: client ") {
            let Some((series, n)) = header.take() else { continue };
            (series, n, client.to_string())
        } else if let Some(rest) = line.strip_prefix("r959 w ") {
            let (head, client) = rest.split_once(": client ").unwrap();
            let (series, n) = head.rsplit_once(", N ").unwrap();
            (series.to_string(), n.parse().unwrap(), client.to_string())
        } else {
            continue;
        };
        let (w, h) = client.split_once(" x ").unwrap();
        let (w, h): (i32, i32) = (w.parse().unwrap(), h.parse().unwrap());
        // (Windows makes no dialog higher than 681: not here.)
        if h >= 681 {
            continue;
        }
        let Some((config, shown)) = config_of(&series, n) else { panic!("no dialog for {series:?}") };
        let plan = layout(&config, shown, &round959_measure);
        assert_eq!(plan.client, (w, h), "{series}, N {n}");
        checked += 1;
    }
    assert_eq!(checked, 910, "the dialogs replayed");
    // Dialogs 902 and 905 of run 50496667160: a progress bar 10 above
    // command links, the panel's end 10 below them (350 x 194).
    let links = vec![(100, units("The first\nA note about the first.")), (101, units("The second"))];
    let config = Config { flags: TDF_SHOW_PROGRESS_BAR | TDF_USE_COMMAND_LINKS, buttons: links, main: units("The main instruction"), ..Config::default() };
    for icon in [false, true] {
        let plan = layout(&config, Shown { icon, ..Shown::default() }, &round959_measure);
        let left = if icon { 52 } else { 10 };
        assert_eq!((plan.client, plan.progress.map(|r| (r.left, r.top, r.bottom))), ((350, 194), Some((left, 61, 76))));
        assert_eq!(plan.links.iter().map(|r| (r.top, r.height())).collect::<Vec<_>>(), [(86, 57), (143, 41)]);
    }
}

/// #992: the width of a height is ⌊5 ⌊√(210 h)⌋ / 3⌋ (`taskdlg.c`
/// round 991 part T, run 50504412777 on Windows Server 2025 and
/// 2022: every height from 191 to 681 that lines of the main
/// instruction (21), of the content (15) and radio buttons (22) make,
/// 454 of them, each exact; testdata/taskdialog-widths-windows.txt's
/// `r992 h` lines, replayed through the whole layout).
#[test]
fn a_task_dialogs_width_follows_its_height_as_windows_makes_it() {
    // Examples of the rule, and its lattice: 0, 1 or 3 modulo 5.
    assert_eq!([200, 221, 289, 557, 672, 684, 706, 1002].map(width_for_height), [340, 358, 410, 570, 625, 630, 641, 763]);
    assert!((1..2000).all(|h| [0, 1, 3].contains(&(width_for_height(h) % 5))));
    let lines = |n: usize| -> Vec<u16> { units(&vec!["n"; n].join("\n")) };
    let mut checked = 0;
    for line in include_str!("../testdata/taskdialog-widths-windows.txt").lines() {
        // "r992 h main M, content N, radios R: client W x H".
        let Some(rest) = line.strip_prefix("r992 h main ") else { continue };
        let numbers: Vec<i32> = rest.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap()).collect();
        let [main, content, radios, w, h] = numbers[..] else { panic!("{line}") };
        if h >= 681 {
            continue;
        }
        let config = Config {
            main: lines(main as usize),
            content: lines(content as usize),
            radios: (0..radios).map(|k| (200 + k as u32, units(&format!("R{k}")))).collect(),
            ..Config::default()
        };
        let plan = layout(&config, Shown::default(), &round959_measure);
        assert_eq!(plan.client, (w, h), "{line}");
        checked += 1;
    }
    assert_eq!(checked, 454, "the dialogs replayed");
}
