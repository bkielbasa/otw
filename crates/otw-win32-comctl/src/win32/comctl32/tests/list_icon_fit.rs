//! Every kept icon view line of `scripts/windows-oracle/lv1066.c`'s
//! runs of steps (`run1125`) against OTW: items 0 to 4's
//! LVM_GETITEMPOSITION after each step in the large or the small icon
//! view (#1225, #1264, #1271).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icon_line::Bench;
use super::*;

/// The kept rounds with runs of steps, and whether each is version 6's.
const KEPT: [(&str, &str, bool); 46] = [
    ("lv1124", include_str!("../../testdata/lv1124-windows.txt"), false),
    ("lv1124v6", include_str!("../../testdata/lv1124v6-windows.txt"), true),
    ("lv1125", include_str!("../../testdata/lv1125-windows.txt"), false),
    ("lv1125v6", include_str!("../../testdata/lv1125v6-windows.txt"), true),
    ("lv1187", include_str!("../../testdata/lv1187-windows.txt"), false),
    ("lv1187v6", include_str!("../../testdata/lv1187v6-windows.txt"), true),
    ("lv1201", include_str!("../../testdata/lv1201-windows.txt"), false),
    ("lv1201v6", include_str!("../../testdata/lv1201v6-windows.txt"), true),
    ("lv1205", include_str!("../../testdata/lv1205-windows.txt"), false),
    ("lv1205v6", include_str!("../../testdata/lv1205v6-windows.txt"), true),
    ("lv1219", include_str!("../../testdata/lv1219-windows.txt"), false),
    ("lv1219v6", include_str!("../../testdata/lv1219v6-windows.txt"), true),
    ("lv1236", include_str!("../../testdata/lv1236-windows.txt"), false),
    ("lv1236v6", include_str!("../../testdata/lv1236v6-windows.txt"), true),
    ("lv1237", include_str!("../../testdata/lv1237-windows.txt"), false),
    ("lv1237v6", include_str!("../../testdata/lv1237v6-windows.txt"), true),
    ("lv1237b", include_str!("../../testdata/lv1237b-windows.txt"), false),
    ("lv1237bv6", include_str!("../../testdata/lv1237bv6-windows.txt"), true),
    ("lv1245", include_str!("../../testdata/lv1245-windows.txt"), false),
    ("lv1245v6", include_str!("../../testdata/lv1245v6-windows.txt"), true),
    ("lv1249", include_str!("../../testdata/lv1249-windows.txt"), false),
    ("lv1249v6", include_str!("../../testdata/lv1249v6-windows.txt"), true),
    ("lv1263", include_str!("../../testdata/lv1263-windows.txt"), false),
    ("lv1263v6", include_str!("../../testdata/lv1263v6-windows.txt"), true),
    ("lv1273", include_str!("../../testdata/lv1273-windows.txt"), false),
    ("lv1273v6", include_str!("../../testdata/lv1273v6-windows.txt"), true),
    ("lv1284", include_str!("../../testdata/lv1284-windows.txt"), false),
    ("lv1284v6", include_str!("../../testdata/lv1284v6-windows.txt"), true),
    ("lv1286", include_str!("../../testdata/lv1286-windows.txt"), false),
    ("lv1286v6", include_str!("../../testdata/lv1286v6-windows.txt"), true),
    ("lv1298", include_str!("../../testdata/lv1298-windows.txt"), false),
    ("lv1298v6", include_str!("../../testdata/lv1298v6-windows.txt"), true),
    ("lv1298b", include_str!("../../testdata/lv1298b-windows.txt"), false),
    ("lv1298bv6", include_str!("../../testdata/lv1298bv6-windows.txt"), true),
    ("lv1299", include_str!("../../testdata/lv1299-windows.txt"), false),
    ("lv1299v6", include_str!("../../testdata/lv1299v6-windows.txt"), true),
    ("lv1299b", include_str!("../../testdata/lv1299b-windows.txt"), false),
    ("lv1299bv6", include_str!("../../testdata/lv1299bv6-windows.txt"), true),
    ("lv1308", include_str!("../../testdata/lv1308-windows.txt"), false),
    ("lv1308v6", include_str!("../../testdata/lv1308v6-windows.txt"), true),
    ("lv1318", include_str!("../../testdata/lv1318-windows.txt"), false),
    ("lv1318v6", include_str!("../../testdata/lv1318v6-windows.txt"), true),
    ("lv1329", include_str!("../../testdata/lv1329-windows.txt"), false),
    ("lv1329v6", include_str!("../../testdata/lv1329v6-windows.txt"), true),
    ("lv1271", include_str!("../../testdata/lv1271-windows.txt"), false),
    ("lv1271v6", include_str!("../../testdata/lv1271v6-windows.txt"), true),
];

/// The other fonts of lv1205's F steps.
const OTHERS: [(&str, &str, i32); 9] =
    [("t", "Tahoma", -11), ("c", "Courier New", -16), ("s", "Segoe UI", -20), ("r", "Times New Roman", -24), ("b", "Segoe UI Bold", -12), ("m", "MS Sans Serif", -11), ("v", "Verdana", -13), ("g", "Georgia", -15), ("n", "Consolas", -13)];

/// Whether `Bench::step` (or this replay) does what the probe's step
/// does: the steps of other rounds (clicks, columns, sorting, ...) end
/// the run's comparison.
fn replayed(step: &str) -> bool {
    let (letter, rest) = step.split_at(1);
    let number = !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    match letter {
        "L" | "S" | "X" | "I" | "o" => number,
        "F" => rest.is_empty() || rest == "a" || rest == "0" || OTHERS.iter().any(|(l, _, _)| *l == rest),
        "C" | "z" => rest == "0" || rest == "1",
        "E" => rest.is_empty() || rest == "0",
        "P" => rest.is_empty() || number,
        "R" | "H" | "Y" | "a" | "k" | "g" | "n" => rest.is_empty(),
        "T" => ["", "i", "w", "n", "x", "h", "s", "c"].contains(&rest),
        "V" | "M" => ["icon", "small", "list", "report"].contains(&rest),
        "G" => ["0", "1", "2", "3", "4", "5"].contains(&rest),
        _ => false,
    }
}

/// The numbers of `text`, with their signs.
fn signed(text: &str) -> Vec<i32> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect()
}

/// One kept round replayed: (icon view lines compared, those whose five
/// points are Windows') and the lines that are not.
fn fit(oracle: &str, v6: bool) -> ((usize, usize), Vec<String>) {
    let (ctx, mut program, _) = program_list(4, 0);
    let program = &mut program;
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    let bench = Bench { ctx: &ctx, v6 };
    let fonts = (font_handle(&ctx, "Segoe UI", -12), font_handle(&ctx, "Arial", -20));
    let others = OTHERS.map(|(letter, face, height)| (letter, font_handle(&ctx, face, height)));
    let (mut lv, mut name, mut alive) = (0, "", false);
    let (mut compared, mut same, mut wrong) = (0, 0, Vec::new());
    for line in oracle.lines() {
        if let Some(run) = line.strip_prefix("lv1125: ") {
            // (The probe sets the system back after each run.)
            bench.step(program, lv, "G0", fonts);
            alive = run.split(' ').all(replayed);
            (name, lv) = (run, if alive { bench.start(program, run) } else { 0 });
            continue;
        }
        let Some((step, rest)) = line.strip_prefix("  ").and_then(|l| l.split_once(": ")) else { continue };
        if !alive || step.contains(' ') || !["icon ", "small ", "list ", "report "].iter().any(|view| rest.starts_with(view)) {
            continue;
        }
        match (others.iter().find(|(letter, _)| step.strip_prefix('F') == Some(letter)), step) {
            (_, "k" | "g") => {}
            (_, "n") => drop(super::list_sort::set_item_text(&ctx, program, lv, 0, 0, Some("A longer label of item 0"))),
            (Some(&(_, font)), _) => drop(listview_proc(&ctx, program, lv, user::WM_SETFONT, font, 1)),
            (None, _) => bench.step(program, lv, step, fonts),
        }
        // (The probe's own line of the bar after the points.)
        let view = view_of(&ctx, lv);
        if matches!(view, LVS_ICON | LVS_SMALLICON) && (rest.starts_with("icon ") || rest.starts_with("small ")) {
            let theirs = signed(&rest[rest.find(" at ").unwrap()..rest.find(" bounds ").unwrap()]);
            let ours: Vec<i32> = (0..5).flat_map(|index| <[i32; 2]>::from(super::list_icons::lv_position(&ctx, program, lv, index).1)).collect();
            compared += 1;
            if ours == theirs {
                same += 1;
            } else {
                wrong.push(format!("version 6 {v6}, {name}: {step}: {ours:?} for {theirs:?}"));
            }
        }
        if matches!(view, LVS_ICON | LVS_SMALLICON) {
            for code in [6, 1, 6] {
                listview_proc(&ctx, program, lv, 0x0115, code, 0);
            }
        }
    }
    bench.step(program, lv, "G0", fonts);
    ((compared, same), wrong)
}

/// The fit of OTW's icon views against every kept round: per round,
/// the icon view lines compared and those whose points are Windows'. A
/// change of the icon views' layout that loses a line that fitted moves
/// these counts down (the lines not fitting are printed).
#[test]
fn the_icon_views_points_fit_the_kept_rounds() {
    let (mut counts, mut misfits) = (Vec::new(), Vec::new());
    for (round, oracle, v6) in KEPT {
        let (count, wrong) = fit(oracle, v6);
        for line in &wrong {
            eprintln!("fit {round}: {line}");
            misfits.push(format!("{round}: {}", line.split(": [").next().unwrap()));
        }
        if count.0 > 0 {
            counts.push((round, count.0, count.1));
        }
    }
    eprintln!("fit counts {counts:?}");
    eprintln!("fit misfits {misfits:?}");
    // (The lines whose points are not Windows': version 5's large icons
    // arranged again after their images were taken away (L0, 16 right of
    // Windows'); held over the view set again and over report view (in
    // a column where Windows arranges them in rows); version 6's small
    // icons in fonts OTW has no Windows measure of (Verdana, Georgia,
    // Consolas).)
    assert_eq!(misfits, MISFITS);
    // (Rounds with icon view lines: those compared, those that fit.)
    assert_eq!(counts, COUNTS);
}

const MISFITS: [&str; 12] = [
    "lv1124: version 6 false, Vicon L32 Vicon: Vicon",
    "lv1125: version 6 false, Vicon L32 L0 T: T",
    "lv1125: version 6 false, Vicon L32 L0 P R: P",
    "lv1125: version 6 false, Vicon L32 L0 P R: R",
    "lv1201: version 6 false, Vicon L32 G1 L0 G0 T: T",
    "lv1205: version 6 false, Vicon L32 Vreport Vicon: Vicon",
    "lv1205v6: version 6 true, Vsmall Fv S16: S16",
    "lv1205v6: version 6 true, Vsmall Fg S16: S16",
    "lv1205v6: version 6 true, Vsmall Fn S16: S16",
    "lv1205v6: version 6 true, Vsmall Fv Vlist Vsmall: Vsmall",
    "lv1205v6: version 6 true, Vsmall Fg Vlist Vsmall: Vsmall",
    "lv1205v6: version 6 true, Vsmall Fn Vlist Vsmall: Vsmall",
];

const COUNTS: [(&str, usize, usize); 20] = [
    ("lv1124", 222, 221),
    ("lv1124v6", 220, 220),
    ("lv1125", 735, 732),
    ("lv1125v6", 727, 727),
    ("lv1187", 24, 24),
    ("lv1187v6", 24, 24),
    ("lv1201", 357, 356),
    ("lv1201v6", 354, 354),
    ("lv1205", 575, 574),
    ("lv1205v6", 563, 557),
    ("lv1219", 48, 48),
    ("lv1219v6", 48, 48),
    ("lv1237b", 57, 57),
    ("lv1237bv6", 57, 57),
    ("lv1245", 67, 67),
    ("lv1245v6", 67, 67),
    ("lv1308", 211, 211),
    ("lv1308v6", 211, 211),
    ("lv1271", 273, 273),
    ("lv1271v6", 273, 273),
];
