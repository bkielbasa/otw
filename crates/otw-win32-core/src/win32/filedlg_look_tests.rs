//! Tests of which dialog GetOpenFileName / GetSaveFileName show (#2346):
//! the item dialog without a hook or template, the Explorer-style one
//! with either, the old one without OFN_EXPLORER - and the place the
//! item dialog keeps. Windows' lines (`testdata/filedlg2345-windows.txt`,
//! `scripts/windows-oracle/filedlg2345.c`, groups look, keep and
//! keep-again) replayed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2345-windows.txt");
const WS_THICKFRAME: u32 = 0x0004_0000;

/// One round of the measurement.
#[derive(Debug, Default)]
struct Round {
    name: String,
    save: bool,
    /// Shown through IFileOpenDialog, not GetOpenFileName.
    shell: bool,
    flags: u32,
    flags_ex: u32,
    shown: (i32, i32, i32, i32),
    least: (i32, i32),
    look: String,
    moved: Option<(i32, i32, i32, i32)>,
}

fn word<'a>(line: &'a str, label: &str) -> &'a str {
    line[line.find(label).unwrap() + label.len()..].split_whitespace().next().unwrap().trim_end_matches(',')
}

fn pair(text: &str, by: char) -> (i32, i32) {
    let (a, b) = text.split_once(by).unwrap();
    (a.parse().unwrap(), b.parse().unwrap())
}

/// `window X,Y WxH` of a line.
fn window(line: &str) -> (i32, i32, i32, i32) {
    let mut parts = line[line.find("window ").unwrap() + 7..].split_whitespace();
    let (x, y) = pair(parts.next().unwrap(), ',');
    let (w, h) = pair(parts.next().unwrap(), 'x');
    (x, y, w, h)
}

fn rounds(group: &str) -> Vec<Round> {
    let mut all: Vec<Round> = Vec::new();
    for line in WINDOWS.lines().skip_while(|l| !l.starts_with(&format!("group {group}:"))).skip(1).take_while(|l| !l.starts_with("end of group")) {
        if let Some(rest) = line.strip_prefix("round ") {
            let shell = rest.contains(": IFile");
            let (name, asked) = rest.rsplit_once(if shell { ": IFile" } else { ": Get" }).unwrap();
            let hex = |label: &str| if shell { 0 } else { u32::from_str_radix(word(asked, label), 16).unwrap() };
            all.push(Round { name: name.into(), save: asked.starts_with("Save"), shell, flags: hex("flags "), flags_ex: hex("FlagsEx "), ..Round::default() });
        } else if line.starts_with("  shown:") {
            let last = all.last_mut().unwrap();
            last.shown = window(line);
            last.least = pair(word(line, "min track "), 'x');
        } else if let Some(look) = line.strip_prefix("  look: ") {
            all.last_mut().unwrap().look = look.into();
        } else if line.starts_with("  after SetWindowPos:") {
            all.last_mut().unwrap().moved = Some(window(line));
        }
    }
    all
}

fn hear(_: &ApiContext, _: &mut dyn GuestMemory, _: u32, _: u32, _: &Event<'_>) -> u32 {
    0
}

/// The dialog `round` asks for, in `ctx`: its window, not closed.
fn show(ctx: &ApiContext, memory: &mut Memory, round: &Round) -> u32 {
    ofn(memory, true, "", "C:\\Dokumenty", 1);
    if round.shell {
        set_flags(memory, OFN_EXPLORER | OFN_HIDEREADONLY);
        listen_as(ctx, OFN, hear, 7, ItemAsk::default());
    } else {
        set_flags(memory, round.flags);
        // (Round l5 gives OFN_ENABLEHOOK and no hook.)
        if round.flags & OFN_ENABLEHOOK != 0 && !round.name.starts_with("l5 ") {
            View::new(memory, &OPENFILENAME, OFN).set(memory, 18, HOOK);
        }
    }
    let request = read_request(ctx, memory, OFN, round.save, true);
    open(ctx, memory, &request, 0).unwrap().0
}

fn close(ctx: &ApiContext, memory: &mut Memory, dialog: u32) {
    finish(ctx, dialog);
    user::destroy_window(ctx, memory, dialog);
}

fn has_grip(ctx: &ApiContext, dialog: u32) -> bool {
    ctx.shared.borrow().gui.windows.iter().any(|w| w.parent == dialog && w.class == "ScrollBar" && w.id == bars::GRIP_ID)
}

/// Every round of group look, for 32- and 64-bit programs: which flags
/// give the item dialog (625 x 480, sizable, a grip, its least size
/// 625 x 306 for Open and 625 x 182 for Save As), which the
/// Explorer-style one (571 x 421 with the Read only box, not sizable),
/// which the old one. (OFN_EX_NOPLACESBAR's dialog is not in OTW,
/// #2359; a template is only in the flags here.)
#[test]
fn the_flags_choose_the_dialog_as_on_windows() {
    let all = rounds("look");
    assert_eq!(all.len(), 15, "the rounds kept");
    let mut looks = [0; 3];
    for ptr in [4, 8] {
        for round in all.iter().filter(|r| r.flags_ex == 0) {
            let what = format!("ptr {ptr}, {}", round.name);
            if round.look.starts_with("old style") {
                assert!(!explorer(round.flags), "{what}");
                looks[2] += 1;
                continue;
            }
            assert!(explorer(round.flags), "{what}");
            let item = round.look.starts_with("item dialog");
            assert_eq!(shows_item(round.flags), item, "{what}");
            assert_eq!(round.look.contains("size grip"), item, "{what}: Windows' grip");
            looks[usize::from(!item)] += 1;
            if round.flags & OFN_ENABLETEMPLATEHANDLE != 0 {
                continue;
            }
            let (ctx, _drive) = context();
            ctx.shared.borrow_mut().x64 = ptr == 8;
            let mut memory = Memory::new(ptr);
            let dialog = show(&ctx, &mut memory, round);
            assert_eq!(place(&ctx, dialog), round.shown, "{what}: where and how big");
            let style = ctx.shared.borrow().gui.window(dialog).unwrap().style;
            let track = with_state(&ctx, dialog, |s| s.track.0).unwrap();
            assert_eq!(style & WS_THICKFRAME != 0, item, "{what}: sizable");
            assert_eq!(has_grip(&ctx, dialog), item, "{what}: the grip");
            if item {
                assert_eq!(track, round.least, "{what}: its least size");
            }
            close(&ctx, &mut memory, dialog);
        }
    }
    assert_eq!(looks, [20, 4, 4], "item dialogs, Explorer-style ones, old ones (both pointer sizes)");
}

/// Groups keep and keep-again in their order, for 32- and 64-bit
/// programs: a GetOpenFileName dialog without a hook comes up where the
/// last one was closed, Open as Save As, shares that with the item
/// dialogs (IFileOpenDialog) both ways, also after the program started
/// again; a dialog with a hook comes up as ever and changes nothing.
#[test]
fn a_dialog_without_a_hook_keeps_its_place_with_the_item_dialogs() {
    let all: Vec<Round> = rounds("keep").into_iter().chain(rounds("keep-again")).collect();
    assert_eq!(all.len(), 9, "the rounds kept");
    for ptr in [4, 8] {
        let (ctx, _drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut memory = Memory::new(ptr);
        for round in &all {
            let what = format!("ptr {ptr}, {}", round.name);
            let dialog = show(&ctx, &mut memory, round);
            assert_eq!(place(&ctx, dialog), round.shown, "{what}");
            if let Some((x, y, w, h)) = round.moved {
                user::set_window_pos(&ctx, &mut memory, dialog, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                assert_eq!(place(&ctx, dialog), (x, y, w, h), "{what}: moved");
            }
            close(&ctx, &mut memory, dialog);
        }
    }
}

/// What the measurement says, in short.
#[test]
fn the_kept_rounds_hold_each_case() {
    let look = rounds("look");
    let of = |name: &str| look.iter().find(|r| r.name.starts_with(name)).unwrap();
    assert_eq!((of("l2 ").flags, of("l2 ").shown, of("l2 ").look.as_str()), (0, (0, 0, 625, 480), "item dialog, size grip, cmb13"));
    assert_eq!((of("l5 ").flags, of("l5 ").shown), (OFN_EXPLORER | OFN_ENABLEHOOK, (0, 0, 571, 421)));
    assert_eq!((of("l14 ").save, of("l14 ").least, of("l1 ").least), (true, (625, 182), (625, 306)));
    assert!(of("l10 ").look.starts_with("old style") && of("l11 ").flags_ex == 1 && of("l11 ").look.starts_with("Explorer style"));
    let keep = rounds("keep");
    assert_eq!(keep.iter().filter(|r| r.shell).count(), 2);
    assert_eq!((keep[1].shown, keep[5].shown, keep[6].shown), ((30, 40, 700, 500), (60, 70, 800, 520), (0, 0, 571, 424)));
}
