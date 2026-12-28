//! Tests of where a program's first file dialog comes up by what its
//! owner is (#2464): Windows' places (`testdata/fdplace2464-windows.txt`,
//! printed by `scripts/windows-oracle/fdplace2464.c`) with owners made
//! here as the probe's were: a child window, a hidden, a minimised, an
//! owned one, another process's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::tests::{context, keys, ofn, set_flags, Memory, HOOK, OFN};
use super::*;
use crate::win32::embed;
use crate::win32::gfx::Rect;
use crate::win32::kobj;

const WINDOWS: &str = include_str!("testdata/fdplace2464-windows.txt");
const WORK: Rect = Rect { left: 0, top: 0, right: 1024, bottom: 720 };
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

type Bounds = (i32, i32, i32, i32);
const DIALOGS: [(&str, u32); 3] = [("item", OFN_EXPLORER), ("hook", OFN_EXPLORER | OFN_ENABLEHOOK | OFN_ENABLESIZING), ("old", OFN_ENABLEHOOK)];

fn pair(text: &str, by: char) -> (i32, i32) {
    let (a, b) = text.trim_end_matches([',', ';', ':']).split_once(by).unwrap();
    (a.parse().unwrap(), b.parse().unwrap())
}

/// `x,y WxH` at the start of `text`.
fn bounds(text: &str) -> Bounds {
    let mut words = text.split_whitespace();
    let ((x, y), (w, h)) = (pair(words.next().unwrap(), ','), pair(words.next().unwrap(), 'x'));
    (x, y, w, h)
}

/// An owner as the probe had it.
#[derive(Debug, Default)]
struct Owner {
    name: &'static str,
    /// Its rectangle, its top-level window's and that one's client
    /// area's corner (None: no owner).
    at: Option<(Bounds, Bounds, (i32, i32))>,
    /// Where each of `DIALOGS` came up.
    shown: Vec<Bounds>,
}

fn owners() -> Vec<Owner> {
    let mut all: Vec<Owner> = Vec::new();
    let window = |line: &str| (bounds(line.split_once("window ").unwrap().1), pair(line.split_once("client at ").unwrap().1.split(' ').next().unwrap(), ','));
    for line in WINDOWS.lines().take_while(|l| !l.starts_with("again-")) {
        if let Some(rest) = line.strip_prefix("owner ") {
            let (name, at) = match rest.split_once(": ") {
                Some((name, place)) => {
                    let (rect, client) = window(place);
                    (name, Some((rect, rect, client)))
                }
                None => (rest, None),
            };
            all.push(Owner { name, at, shown: Vec::new() });
        } else if let Some(place) = line.strip_prefix("  its top-level window: ") {
            let (rect, client) = window(place);
            let at = all.last_mut().unwrap().at.as_mut().unwrap();
            (at.1, at.2) = (rect, client);
        } else if let Some((_, place)) = line.strip_prefix("  ").and_then(|l| l.split_once(' ')) {
            all.last_mut().unwrap().shown.push(bounds(place));
        }
    }
    assert_eq!(all.len(), 23);
    assert!(all.iter().all(|o| o.shown.len() == 3));
    all
}

/// The places alone: each dialog at its owner's top-level window's
/// client corner, as `item_place`, `origin` and `old_origin` pull it
/// into the work area.
#[test]
fn a_first_dialog_is_placed_by_its_owners_top_level_window() {
    for owner in owners() {
        let corner = owner.at.map(|(_, _, client)| client);
        let [item, hook, old] = owner.shown[..] else { panic!() };
        assert_eq!(filedlg_place::item_place(corner, (1024, 768), WORK, 96), item, "{owner:?}");
        assert_eq!(filedlg_place::origin(corner, (hook.2, hook.3), WORK), (hook.0, hook.1), "{owner:?}");
        assert_eq!(filedlg_place::old_origin(corner, (old.2, old.3), WORK, 96), (old.0, old.1), "{owner:?}");
    }
}

fn screen(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.screen = (1024, 768);
    shared.gui.ext.get_mut::<user::KeptParameters>().work_area = Some(WORK);
}

/// Another program running on the same system.
fn another_process(first: &ApiContext) -> ApiContext {
    let ctx = ApiContext { procs: first.procs.clone(), builtin: first.builtin.clone(), ..ApiContext::default() };
    ctx.shared.borrow_mut().pid = kobj::with(|k| k.new_pid(1, false));
    screen(&ctx);
    ctx
}

fn window(ctx: &ApiContext, memory: &mut Memory, style: u32, (x, y, width, height): Bounds, parent: u32) -> u32 {
    let hwnd = user::create_window(ctx, memory, CreateParams { class: "#32770".into(), style, x, y, width, height, parent, ..CreateParams::default() });
    assert_ne!(hwnd, 0);
    hwnd
}

/// The owner `kind` of the probe with its top-level window at `top`.
fn make(ctx: &ApiContext, memory: &mut Memory, kind: &str, rect: Bounds, top: Bounds, client: (i32, i32)) -> u32 {
    let framed = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
    match kind {
        "child" | "child0" | "childhidden" => {
            let above = window(ctx, memory, framed, top, 0);
            let shown = if kind == "child" { WS_VISIBLE } else { 0 };
            window(ctx, memory, WS_CHILD | shown, (rect.0 - client.0, rect.1 - client.1, rect.2, rect.3), above)
        }
        "hidden" => window(ctx, memory, WS_OVERLAPPEDWINDOW, rect, 0),
        "popup" => window(ctx, memory, user::WS_POPUP | WS_VISIBLE, rect, 0),
        "message" => window(ctx, memory, WS_OVERLAPPEDWINDOW, rect, user::HWND_MESSAGE),
        "owned" => {
            let below = window(ctx, memory, framed, (20, 10, 500, 400), 0);
            // (The probe's had a caption and a dialog's frame, 8 and 31
            // here as on Windows with a sizing one.)
            window(ctx, memory, user::WS_POPUP | WS_OVERLAPPEDWINDOW | WS_VISIBLE, rect, below)
        }
        "minimised" => {
            let hwnd = window(ctx, memory, framed, (120, 70, 500, 400), 0);
            ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().minimized = true;
            hwnd
        }
        "thread" => {
            let hwnd = window(ctx, memory, framed, rect, 0);
            ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().thread = 77;
            hwnd
        }
        // (Maximised: its rectangle is what places the dialog.)
        _ => window(ctx, memory, framed, rect, 0),
    }
}

/// A dialog as `run` opens it, by `owner`.
fn dialog(ctx: &ApiContext, memory: &mut Memory, flags: u32, owner: u32) -> u32 {
    ofn(memory, true, "", "C:\\Dokumenty", 1);
    set_flags(memory, flags | OFN_HIDEREADONLY);
    let view = View::new(memory, &OPENFILENAME, OFN);
    view.set(memory, 1, owner);
    if flags & OFN_ENABLEHOOK != 0 {
        view.set(memory, 18, HOOK);
    }
    let request = read_request(ctx, memory, OFN, false, true);
    let top = if owner != 0 { ctx.shared.borrow().gui.top_level_for(owner).unwrap_or(owner) } else { ctx.shared.borrow().gui.active_hwnd };
    open(ctx, memory, &request, top).unwrap().0
}

/// With an owner window that was destroyed GetOpenFileName and
/// GetSaveFileName answer 0 with CDERR_DIALOGFAILURE and no window
/// comes up, plain or with either hook (#2472; fdplace2464.c, owner
/// destroyed); with one that is there the dialog takes its Enter.
#[test]
fn a_dialog_whose_owner_is_gone_fails() {
    for ptr in [4, 8] {
        let (ctx, _drive) = context();
        screen(&ctx);
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut memory = Memory::new(ptr);
        memory.hook = Some(Box::new(|_: &mut Memory, _: [u32; 4]| 0));
        let there = window(&ctx, &mut memory, WS_OVERLAPPEDWINDOW | WS_VISIBLE, (120, 70, 500, 400), 0);
        let gone = window(&ctx, &mut memory, WS_OVERLAPPEDWINDOW | WS_VISIBLE, (120, 70, 500, 400), 0);
        user::destroy_window(&ctx, &mut memory, gone);
        for (_, flags) in DIALOGS {
            for save in [false, true] {
                for (owner, chosen, error) in [(gone, 0, CDERR_DIALOGFAILURE), (there, 1, 0)] {
                    ofn(&mut memory, true, "notatki.TXT", "C:\\Dokumenty", 1);
                    set_flags(&mut memory, flags | OFN_HIDEREADONLY);
                    let view = View::new(&memory, &OPENFILENAME, OFN);
                    view.set(&mut memory, 1, owner);
                    if flags & OFN_ENABLEHOOK != 0 {
                        view.set(&mut memory, 18, HOOK);
                    }
                    // (What a dialog that came up would take.)
                    ctx.shared.borrow_mut().gui.input.clear();
                    keys(&ctx, "\n");
                    let windows = ctx.shared.borrow().gui.windows.len();
                    let what = format!("ptr {ptr}, flags {flags:#x}, save {save}, owner {owner:#x}");
                    assert_eq!(get_file_name(&ctx, &mut memory, OFN, save, true), chosen, "{what}");
                    assert_eq!(extended_error(&ctx), error, "{what}");
                    assert_eq!(ctx.shared.borrow().gui.windows.len(), windows, "{what}");
                }
            }
        }
    }
}

fn program() -> (ApiContext, crate::win32::crt::TestDir, Memory) {
    let (ctx, drive) = context();
    screen(&ctx);
    let mut memory = Memory::new(4);
    memory.hook = Some(Box::new(|_: &mut Memory, _: [u32; 4]| 0));
    (ctx, drive, memory)
}

/// OTW's three dialogs come up where Windows' did for every owner, this
/// program's and another's (Firefox shows its dialogs from a process of
/// their own: they came up at the screen's corner). The old-style
/// dialog is OTW's own, larger one: its place is compared as its size
/// has it pulled back.
#[test]
fn a_dialog_comes_up_by_its_owner_whichever_window_and_process_it_is() {
    let (ctx, _drive, mut memory) = program();
    let host = another_process(&ctx);
    let mut host_memory = Memory::new(8);
    for owner in owners() {
        let hwnd = match (owner.name, owner.at) {
            ("desktop", _) => user::DESKTOP_HWND,
            (name, None) => {
                if name != "none" {
                    let active = window(&ctx, &mut memory, WS_OVERLAPPEDWINDOW | WS_VISIBLE, (120, 70, 500, 400), 0);
                    ctx.shared.borrow_mut().gui.active_hwnd = active;
                }
                0
            }
            (name, Some((rect, top, client))) => {
                let hwnd = match name.strip_prefix("other-") {
                    Some(kind) => {
                        let hwnd = make(&host, &mut host_memory, kind, rect, top, client);
                        embed::publish(&host);
                        hwnd
                    }
                    None => make(&ctx, &mut memory, name, rect, top, client),
                };
                assert_eq!(filedlg_place::owner_corners(&ctx, hwnd), Some(((top.0, top.1), client)), "{}: the owner as the probe's", owner.name);
                assert!(!filedlg_place::owner_gone(&ctx, hwnd), "{}: it is there", owner.name);
                hwnd
            }
        };
        for ((name, flags), shown) in DIALOGS.into_iter().zip(&owner.shown) {
            let made = dialog(&ctx, &mut memory, flags, hwnd);
            let at = place(&ctx, made);
            if name == "old" {
                let corner = owner.at.map(|(_, _, client)| client);
                assert_eq!((at.0, at.1), filedlg_place::old_origin(corner, (at.2, at.3), WORK, 96), "old by {}", owner.name);
                if at.2 <= WORK.right - shown.0 && at.3 <= WORK.bottom - 4 - shown.1 {
                    assert_eq!((at.0, at.1), (shown.0, shown.1), "old by {}", owner.name);
                }
            } else {
                assert_eq!(at, *shown, "{name} by {}", owner.name);
            }
            // (Not closed by the user: it leaves no place.)
            user::destroy_window(&ctx, &mut memory, made);
        }
    }
    let pid = host.shared.borrow().pid;
    kobj::with(|k| k.end(pid, 0));
}

/// The rounds again-other and again-child: the first dialog moved and
/// closed, the next one comes up there while its owner's top-level
/// window is where it was (another process's; a child or its top-level
/// window; the child moved in it), else at the owner's corner; the
/// old-style one always as a first.
#[test]
fn the_next_dialog_knows_the_owners_window_again() {
    let shown = |group: &str, round: &str, dialog: &str| {
        let line = WINDOWS.lines().skip_while(|l| !l.starts_with(group)).find(|l| l.trim_start().starts_with(round)).unwrap();
        bounds(line.split_once(&format!("{dialog} ")).unwrap().1)
    };
    for (name, flags) in DIALOGS {
        for group in ["again-other", "again-child"] {
            let (ctx, _drive, mut memory) = program();
            let host = another_process(&ctx);
            let mut host_memory = Memory::new(8);
            let (first, client) = ((120, 70, 500, 400), (128, 101));
            let owner = if group == "again-other" { make(&host, &mut host_memory, "top", first, first, client) } else { make(&ctx, &mut memory, "child", (178, 161, 200, 100), first, client) };
            embed::publish(&host);
            let mut round = |ctx: &ApiContext, owner: u32, what: &str, moved: bool| {
                let made = dialog(ctx, &mut memory, flags, owner);
                let at = place(ctx, made);
                if !what.is_empty() {
                    let kept = shown(group, what, name);
                    let ours = if name == "old" { (at.0, at.1, kept.2, kept.3) } else { at };
                    assert_eq!(ours, kept, "{name}, {group}: {what}");
                }
                if moved {
                    user::set_window_pos(ctx, &mut memory, made, 0, 10, 10, 700, 500, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                finish(ctx, made);
                user::destroy_window(ctx, &mut memory, made);
            };
            round(&ctx, owner, "", true);
            round(&ctx, owner, "second", false);
            if group == "again-other" {
                user::set_window_pos(&host, &mut host_memory, owner, 0, 160, 110, 500, 400, SWP_NOZORDER | SWP_NOACTIVATE);
                embed::publish(&host);
                round(&ctx, owner, "third", false);
            } else {
                let top = ctx.shared.borrow().gui.window(owner).unwrap().parent;
                round(&ctx, top, "third", true);
                round(&ctx, owner, "", true);
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(owner) {
                    (w.x, w.y) = (90, 80);
                }
                round(&ctx, owner, "sixth", false);
            }
            let pid = host.shared.borrow().pid;
            kobj::with(|k| k.end(pid, 0));
        }
    }
}
