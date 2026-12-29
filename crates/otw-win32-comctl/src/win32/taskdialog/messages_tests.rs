//! Tests of a task dialog's callback, buttons, expander, progress bar, timer, pages and links.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{CALLBACK, DATA, EXPANDED, Program, guests, program, result, sent, units};

/// #887, the LABELS6 guest's dialog as Windows runs it (run
/// 50394543470 and the one after it): the callback hears
/// TDN_DIALOG_CONSTRUCTED, TDN_CREATED and the default radio button;
/// TDM_CLICK_VERIFICATION and TDM_CLICK_RADIO_BUTTON (told twice)
/// change what the dialog returns; a callback's S_FALSE to
/// TDN_BUTTON_CLICKED keeps it open, the next click ends it with the
/// button's id; TDN_DESTROYED is its last word. Both layouts.
#[test]
fn a_task_dialog_tells_its_callback_and_returns_what_was_chosen() {
    for ptr in [4u32, 8] {
        let (ctx, mut p) = program(ptr);
        p.refuse = 1;
        let dialog = open(&ctx, &mut p, guests());
        assert_ne!(dialog, 0);
        assert_eq!(p.seen, [(TDN_DIALOG_CONSTRUCTED, 0), (TDN_CREATED, 0), (TDN_RADIO_BUTTON_CLICKED, 201)]);
        {
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(dialog).unwrap();
            assert_eq!(window.class, "#32770");
            assert_eq!(window.style & user::WS_SYSMENU, 0, "no Cancel button: no close box");
            // Windows' 96C00284 (shown) and 00010101.
            assert_eq!(window.style & 0xFFFF, 0x284, "DS_SETFOREGROUND | DS_MODALFRAME | DS_3DLOOK");
            let wanted = user::WS_POPUP | user::WS_CAPTION | user::WS_CLIPSIBLINGS | user::WS_CLIPCHILDREN;
            assert_eq!(window.style & wanted, wanted);
            assert_eq!(window.ex_style & 0x0001_0101, 0x0001_0101, "WS_EX_CONTROLPARENT | WS_EX_WINDOWEDGE | WS_EX_DLGMODALFRAME");
            let (l, t, r, b) = user::nc_insets_for(window.style, window.ex_style, false);
            assert_eq!((window.x, window.y), place(Rect::new(0, 0, 1024, 768 - user::TASKBAR_HEIGHT), None, (window.width, window.height), (l, t)));
            let _ = (r, b);
            assert_eq!(window.title, "LabelsTask");
            let task = &shared.gui.ext.get::<TaskDialogs>().0[&dialog];
            let style = |hwnd: u32| shared.gui.window(hwnd).unwrap().style;
            assert_eq!(task.buttons.iter().map(|b| b.0).collect::<Vec<_>>(), [100, 101]);
            assert_eq!((style(task.buttons[0].1) & 0xF, style(task.buttons[1].1) & 0xF), (0, 1), "the default button is BS_DEFPUSHBUTTON");
            assert_eq!(shared.gui.window(task.buttons[1].1).unwrap().id, 101, "a button's control id is its id");
            assert_eq!(style(task.radios[0].1) & 0xF, 9, "BS_AUTORADIOBUTTON");
            assert_eq!(shared.gui.window(task.radios[1].1).unwrap().control.check & 3, 1, "the default radio button marked");
            assert_eq!(shared.gui.window(task.radios[0].1).unwrap().control.check & 3, 0);
            assert_ne!(task.verification, 0);
            assert_ne!(task.elements[0], 0, "the content");
            assert_ne!(task.elements[3], 0, "the main instruction");
            assert_eq!((task.elements[1], task.elements[2]), (0, 0), "no expanded information, no footer");
        }
        p.seen.clear();
        task_proc(&ctx, &mut p, dialog, TDM_CLICK_VERIFICATION, 1, 0);
        task_proc(&ctx, &mut p, dialog, TDM_CLICK_RADIO_BUTTON, 200, 0);
        task_proc(&ctx, &mut p, dialog, TDM_CLICK_RADIO_BUTTON, 999, 0);
        task_proc(&ctx, &mut p, dialog, TDM_CLICK_BUTTON, 101, 0);
        assert_eq!(result(&ctx, dialog), None, "refused: still open");
        task_proc(&ctx, &mut p, dialog, TDM_CLICK_BUTTON, 101, 0);
        assert_eq!(result(&ctx, dialog), Some(101));
        assert_eq!(finish(&ctx, &mut p, dialog), (200, true));
        assert_eq!(
            p.seen,
            [(TDN_VERIFICATION_CLICKED, 1), (TDN_RADIO_BUTTON_CLICKED, 200), (TDN_RADIO_BUTTON_CLICKED, 200), (TDN_BUTTON_CLICKED, 101), (TDN_BUTTON_CLICKED, 101), (TDN_DESTROYED, 0)],
            "{ptr}"
        );
        assert!(ctx.shared.borrow().gui.ext.get::<TaskDialogs>().0.is_empty());
    }
}

/// #887, as Windows: a dialog left alone returns its default radio
/// button and TDF_VERIFICATION_FLAG_CHECKED; TDM_CLICK_BUTTON of an
/// id no button has ends it with that id; a button's WM_COMMAND ends
/// it, one from no button of its does not; closing it is IDCANCEL
/// with a Cancel button and nothing without one.
#[test]
fn a_task_dialog_ends_with_the_button_pressed() {
    let (ctx, mut p) = program(8);
    let config = Config { flags: TDF_VERIFICATION_FLAG_CHECKED, callback: 0, ..guests() };
    let dialog = open(&ctx, &mut p, config.clone());
    task_proc(&ctx, &mut p, dialog, TDM_CLICK_BUTTON, 555, 0);
    assert_eq!(result(&ctx, dialog), Some(555));
    assert_eq!(finish(&ctx, &mut p, dialog), (201, true));
    assert!(p.seen.is_empty(), "no callback");

    let dialog = open(&ctx, &mut p, config.clone());
    assert_eq!(task_proc(&ctx, &mut p, dialog, WM_COMMAND, 555, 0), 1);
    assert_eq!(task_proc(&ctx, &mut p, dialog, WM_COMMAND, IDCANCEL, 0), 1, "Escape");
    assert_eq!(task_proc(&ctx, &mut p, dialog, WM_CLOSE, 0, 0), 1);
    assert_eq!(result(&ctx, dialog), None, "no Cancel button: it stays");
    // The radio buttons' and the verification box's own clicks.
    let (radio, verification) = with_task(&ctx, dialog, |t| (t.radios[0].1, t.verification)).unwrap();
    task_proc(&ctx, &mut p, dialog, WM_COMMAND, RADIO_FIRST, radio);
    set_check(&ctx, verification, false);
    task_proc(&ctx, &mut p, dialog, WM_COMMAND, VERIFICATION, verification);
    task_proc(&ctx, &mut p, dialog, WM_COMMAND, 100, 0);
    assert_eq!(result(&ctx, dialog), Some(100));
    assert_eq!(finish(&ctx, &mut p, dialog), (200, false));

    let cancel = Config { common: 0x9, ..Config::default() };
    let dialog = open(&ctx, &mut p, cancel);
    assert_ne!(ctx.shared.borrow().gui.window(dialog).unwrap().style & user::WS_SYSMENU, 0, "a close box");
    task_proc(&ctx, &mut p, dialog, WM_CLOSE, 0, 0);
    assert_eq!(result(&ctx, dialog), Some(IDCANCEL));
    assert_eq!(finish(&ctx, &mut p, dialog), (0, false));
}

/// #887: TDM_SET_ELEMENT_TEXT changes an element's text,
/// TDM_ENABLE_BUTTON a button's state.
#[test]
fn a_task_dialogs_elements_and_buttons_change() {
    let (ctx, mut p) = program(4);
    let dialog = open(&ctx, &mut p, Config { callback: 0, ..guests() });
    unicode::write_wide(&mut p, 0x2_0000, &units("New content"), true);
    task_proc(&ctx, &mut p, dialog, TDM_SET_ELEMENT_TEXT, 0, 0x2_0000);
    task_proc(&ctx, &mut p, dialog, TDM_ENABLE_BUTTON, 100, 0);
    task_proc(&ctx, &mut p, dialog, TDM_ENABLE_RADIO_BUTTON, 201, 0);
    let (content, button, radio) = with_task(&ctx, dialog, |t| (t.elements[0], t.buttons[0].1, t.radios[1].1)).unwrap();
    {
        let shared = ctx.shared.borrow();
        assert_eq!(shared.gui.window(content).unwrap().title, "New content");
        assert!(shared.gui.window(button).unwrap().disabled && shared.gui.window(radio).unwrap().disabled);
    }
    task_proc(&ctx, &mut p, dialog, TDM_ENABLE_BUTTON, 100, 1);
    assert!(!ctx.shared.borrow().gui.window(button).unwrap().disabled);
    finish(&ctx, &mut p, dialog);
}

/// #906: the expander shows and hides the expanded information: the
/// dialog grows and shrinks where it is, its label changes and its
/// callback hears TDN_EXPANDO_BUTTON_CLICKED with 1 and then 0 (as
/// `taskdlg.c`'s dialog 14: "10(1) 10(0)"); TDF_EXPANDED_BY_DEFAULT
/// opens it shown.
#[test]
fn a_task_dialogs_expander_shows_and_hides_its_information() {
    let (ctx, mut p) = program(8);
    let config = Config { expanded: units(EXPANDED), ..guests() };
    let dialog = open(&ctx, &mut p, config.clone());
    let state = |ctx: &ApiContext| {
        let shared = ctx.shared.borrow();
        let task = &shared.gui.ext.get::<TaskDialogs>().0[&dialog];
        let window = shared.gui.window(dialog).unwrap();
        (task.elements[1] != 0, shared.gui.window(task.expander).unwrap().title.clone(), (window.x, window.y, window.width), window.height, user::children(&shared.gui, dialog).len())
    };
    let closed = state(&ctx);
    assert_eq!((closed.0, closed.1.as_str()), (false, "See details"));
    user::set_window_pos(&ctx, &mut p, dialog, 0, 40, 50, 0, 0, 0x1 | 0x4 | 0x10);
    p.seen.clear();
    let expander = with_task(&ctx, dialog, |t| t.expander).unwrap();
    user::set_focus(&ctx, &mut p, expander);
    task_proc(&ctx, &mut p, dialog, WM_COMMAND, EXPANDER, expander);
    let shown = state(&ctx);
    assert_eq!((shown.0, shown.1.as_str(), shown.2), (true, "Hide details", (40, 50, closed.2 .2)), "shown, where the dialog was");
    assert!(shown.3 > closed.3, "{} > {}", shown.3, closed.3);
    assert_eq!(shown.4, closed.4 + 1, "the old controls are gone");
    let again = with_task(&ctx, dialog, |t| t.expander).unwrap();
    assert_eq!(ctx.shared.borrow().gui.focus_hwnd, again, "the focus stays on the expander");
    // What was chosen is kept.
    let (radio, marked) = with_task(&ctx, dialog, |t| (t.radio, t.radios[1].1)).unwrap();
    assert_eq!((radio, is_checked(&ctx, marked)), (201, true));
    task_proc(&ctx, &mut p, dialog, WM_COMMAND, EXPANDER, again);
    let hidden = state(&ctx);
    assert_eq!((hidden.0, hidden.1.as_str(), hidden.2, hidden.3), (false, "See details", (40, 50, closed.2 .2), closed.3));
    assert_eq!(p.seen, [(TDN_EXPANDO_BUTTON_CLICKED, 1), (TDN_EXPANDO_BUTTON_CLICKED, 0)]);
    finish(&ctx, &mut p, dialog);

    let dialog = open(&ctx, &mut p, Config { flags: TDF_EXPANDED_BY_DEFAULT, collapsed_label: units("More"), expanded_label: units("Less"), ..config });
    let (text, label) = with_task(&ctx, dialog, |t| (t.elements[1], t.expander)).unwrap();
    assert_ne!(text, 0);
    assert_eq!(ctx.shared.borrow().gui.window(label).unwrap().title, "Less");
    finish(&ctx, &mut p, dialog);
}

/// #2717: a radio button says it was clicked when the focus reaches it,
/// but not one the focus passes as a page's controls are made anew: what
/// was chosen stays, and the callback hears nothing.
#[test]
fn a_page_made_anew_keeps_the_radio_button_chosen() {
    for ptr in [4, 8] {
        let (ctx, mut p) = program(ptr);
        let dialog = open(&ctx, &mut p, guests());
        for index in [0, 1] {
            for focus_on_it in [true, false] {
                let (id, control) = with_task(&ctx, dialog, |t| t.radios[index]).unwrap();
                task_proc(&ctx, &mut p, dialog, WM_COMMAND, RADIO_FIRST + index as u32, control);
                let button = with_task(&ctx, dialog, |t| t.buttons[0].1).unwrap();
                user::set_focus(&ctx, &mut p, if focus_on_it { control } else { button });
                p.seen.clear();
                rebuild(&ctx, &mut p, dialog);
                let (chosen, control) = with_task(&ctx, dialog, |t| (t.radio, t.radios[index].1)).unwrap();
                assert_eq!((chosen, is_checked(&ctx, control)), (id, true), "{ptr} {index} {focus_on_it}");
                assert!(p.seen.is_empty(), "{:?}", p.seen);
            }
        }
        finish(&ctx, &mut p, dialog);
    }
}

/// #906: the progress bar's messages answer what Windows' do
/// (`taskdlg.c`, run 50482663237, dialogs 19 and 20): the range, the
/// position and the state the ones before; a marquee turned on is
/// PBS_MARQUEE and starts at the range's low end, and its position
/// is not set.
#[test]
fn a_task_dialogs_progress_bar_answers_as_windows_does() {
    let (ctx, mut p) = program(4);
    let dialog = open(&ctx, &mut p, Config { flags: TDF_SHOW_PROGRESS_BAR, callback: 0, ..guests() });
    let bar = with_task(&ctx, dialog, |t| t.bar).unwrap();
    let style = |ctx: &ApiContext| ctx.shared.borrow().gui.window(bar).map(|w| (w.class.clone(), w.style & 0x8));
    assert_eq!(style(&ctx), Some(("msctls_progress32".to_string(), 0)));
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_RANGE, 0, 60 << 16 | 10), 0x0064_0000, "0..100 before");
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 35, 0), 10, "the position came into the range");
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 20, 0), 35);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_STATE, 2, 0), 1, "PBST_NORMAL before PBST_ERROR");
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_STATE, 3, 0), 2);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_MARQUEE_PROGRESS_BAR, 1, 0), 0);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_MARQUEE, 1, 0), 1);
    assert_eq!(style(&ctx).unwrap().1, 0x8, "PBS_MARQUEE");
    assert_eq!(with_task(&ctx, dialog, |t| t.progress), Some(Progress { low: 10, high: 60, pos: 10, state: 3, marquee: true }));
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_MARQUEE_PROGRESS_BAR, 0, 0), 0);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 50, 0), 10);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_RANGE, 0, 200 << 16), 0x003C_000A);
    assert_eq!(style(&ctx).unwrap().1, 0);
    // PBM_GETPOS: the bar itself shows it.
    assert_eq!(user::send(&ctx, &mut p, bar, 0x408, 0, 0), 50);
    finish(&ctx, &mut p, dialog);

    // A marquee from the start: its position is not set, while it
    // is one and after.
    let dialog = open(&ctx, &mut p, Config { flags: TDF_SHOW_MARQUEE_PROGRESS_BAR, callback: 0, ..guests() });
    let bar = with_task(&ctx, dialog, |t| t.bar).unwrap();
    assert_eq!(ctx.shared.borrow().gui.window(bar).unwrap().style & 0x8, 0x8);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 35, 0), 0);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_MARQUEE, 1, 0), 1);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_MARQUEE_PROGRESS_BAR, 0, 0), 0);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 35, 0), 0);
    finish(&ctx, &mut p, dialog);

    // No bar: nothing to answer with.
    let dialog = open(&ctx, &mut p, Config { callback: 0, ..guests() });
    assert_eq!(with_task(&ctx, dialog, |t| t.bar), Some(0));
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_PROGRESS_BAR_POS, 35, 0), 0);
    finish(&ctx, &mut p, dialog);
}

/// #906: with TDF_CALLBACK_TIMER the dialog has a timer of 200
/// milliseconds whose ticks tell the callback TDN_TIMER with the
/// time since the dialog opened, or since the callback last answered
/// S_FALSE (`taskdlg.c`, dialog 22); without the flag there is none.
#[test]
fn a_task_dialogs_timer_tells_its_callback() {
    let (ctx, mut p) = program(8);
    let timers = |ctx: &ApiContext, dialog: u32| ctx.shared.borrow().gui.timers.iter().filter(|t| t.hwnd == dialog).map(|t| (t.id, t.interval, t.proc_va)).collect::<Vec<_>>();
    let plain = open(&ctx, &mut p, guests());
    assert!(timers(&ctx, plain).is_empty());
    task_proc(&ctx, &mut p, plain, WM_TIMER, TIMER as u32, 0);
    finish(&ctx, &mut p, plain);
    p.seen.clear();
    let dialog = open(&ctx, &mut p, Config { flags: TDF_CALLBACK_TIMER, radios: Vec::new(), ..guests() });
    assert_eq!(timers(&ctx, dialog), [(TIMER, 200, 0)]);
    // The dialog opened a second and a half ago.
    let opened = with_task(&ctx, dialog, |t| {
        t.started = t.started.wrapping_sub(1500);
        t.started
    })
    .unwrap();
    p.seen.clear();
    assert_eq!(task_proc(&ctx, &mut p, dialog, WM_TIMER, TIMER as u32, 0), 1);
    assert_eq!(p.seen.len(), 1);
    assert_eq!(p.seen[0].0, TDN_TIMER);
    assert!((1500..1600).contains(&p.seen[0].1), "{} milliseconds", p.seen[0].1);
    assert_eq!(with_task(&ctx, dialog, |t| t.started), Some(opened), "the count goes on");
    p.restart = true;
    task_proc(&ctx, &mut p, dialog, WM_TIMER, TIMER as u32, 0);
    p.restart = false;
    task_proc(&ctx, &mut p, dialog, WM_TIMER, TIMER as u32, 0);
    assert!(p.seen[2].1 < 100, "S_FALSE began the count again: {}", p.seen[2].1);
    // Another timer's tick is not the dialog's.
    assert_eq!(task_proc(&ctx, &mut p, dialog, WM_TIMER, 5, 0), 0);
    assert_eq!(p.seen.len(), 3);
    finish(&ctx, &mut p, dialog);
}

/// #906: TDM_NAVIGATE_PAGE shows another configuration's page in the
/// dialog, where it is; it answers 0, the callback hears
/// TDN_DIALOG_CONSTRUCTED before it answers and TDN_NAVIGATED after,
/// and neither TDN_CREATED nor TDN_DESTROYED (`taskdlg.c`, dialog 26:
/// "7(0) 0(0) 6(200) 7(0)" as the message answers, "1(0)" later). The
/// dialog then ends with the new page's buttons, and nothing of the
/// old page is left chosen.
#[test]
fn a_task_dialog_navigates_to_another_page() {
    let (ctx, mut p) = program(8);
    let dialog = open(&ctx, &mut p, Config { default_radio: 200, ..guests() });
    user::set_window_pos(&ctx, &mut p, dialog, 0, 40, 50, 0, 0, 0x1 | 0x4 | 0x10);
    task_proc(&ctx, &mut p, dialog, TDM_CLICK_VERIFICATION, 1, 0);
    task_proc(&ctx, &mut p, dialog, TDM_ENABLE_BUTTON, 100, 0);
    // The second page: a title, a main instruction, Close, a
    // verification box, the same callback (the 64-bit layout).
    const AT: u32 = 0x2_0000;
    for (index, text) in ["Page two", "The second page", "Do not ask again"].into_iter().enumerate() {
        unicode::write_wide(&mut p, 0x3_0000 + index as u32 * 0x100, &units(text), true);
    }
    p.write_bytes(AT, &[0; 160]).unwrap();
    p.write_u32(AT, 160).unwrap();
    p.write_u32(AT + 24, 0x20).unwrap();
    for (offset, value) in [(28, 0x3_0000u64), (44, 0x3_0100), (92, 0x3_0200), (140, CALLBACK), (148, DATA)] {
        p.write_bytes(AT + offset, &value.to_le_bytes()).unwrap();
    }
    let before = user::children(&ctx.shared.borrow().gui, dialog);
    p.seen.clear();
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_NAVIGATE_PAGE, 0, AT), 0);
    assert_eq!(p.seen, [(TDN_DIALOG_CONSTRUCTED, 0)]);
    {
        let mut shared = ctx.shared.borrow_mut();
        let posted: Vec<u32> = shared.gui.posted.iter().filter(|m| m.hwnd == dialog).map(|m| m.message).collect();
        assert!(posted.contains(&NAVIGATED), "{posted:x?}");
        shared.gui.posted.clear();
        let window = shared.gui.window(dialog).unwrap();
        assert_eq!((window.x, window.y, window.title.as_str()), (40, 50, "Page two"));
        assert_eq!(window.style & user::WS_SYSMENU, 0, "Close alone does not cancel");
        assert!(before.iter().all(|&old| shared.gui.window(old).is_none()), "the first page's controls are gone");
        let task = &shared.gui.ext.get::<TaskDialogs>().0[&dialog];
        assert_eq!(task.buttons.iter().map(|b| b.0).collect::<Vec<_>>(), [8]);
        assert_eq!((task.radios.len(), task.radio, task.verified, task.disabled.len()), (0, 0, false, 0));
        assert_ne!(task.verification, 0);
    }
    task_proc(&ctx, &mut p, dialog, NAVIGATED, 0, 0);
    task_proc(&ctx, &mut p, dialog, WM_COMMAND, 100, 0);
    assert_eq!(result(&ctx, dialog), None, "no button of this page");
    task_proc(&ctx, &mut p, dialog, WM_COMMAND, 8, 0);
    assert_eq!(result(&ctx, dialog), Some(8));
    assert_eq!(finish(&ctx, &mut p, dialog), (0, false));
    assert_eq!(p.seen, [(TDN_DIALOG_CONSTRUCTED, 0), (TDN_NAVIGATED, 0), (TDN_BUTTON_CLICKED, 8), (TDN_DESTROYED, 0)]);
}

/// #991: Tab goes through a task dialog's SysLinks' links, in
/// Windows' order, and Return on one tells TDN_HYPERLINK_CLICKED
/// (`taskdlg.c` round 991, run 50505114731, dialog 9911: from OK,
/// Cancel, the footer's link, the content's three links, OK; Shift+Tab
/// from the content's first link: the footer's, Cancel, OK, the
/// content's first; Return on the content's links "one", "two", "",
/// on the footer's "foot").
#[test]
fn tab_goes_through_a_task_dialogs_links_as_on_windows() {
    let (ctx, mut p) = program(8);
    let content = "Content with <a href=\"one\">the first link</a> and <A HREF=\"two\">another</A>, and <a>one without a target</a>.";
    let config = Config {
        flags: TDF_ENABLE_HYPERLINKS,
        main: units("The main instruction"),
        content: units(content),
        footer: units("With <a href=\"foot\">a footer link</a>."),
        common: 0x1 | TDCBF_CANCEL_BUTTON,
        callback: CALLBACK,
        data: DATA,
        ..Config::default()
    };
    let dialog = open(&ctx, &mut p, config);
    let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
    let (content, footer) = (task.elements[0], task.elements[2]);
    let ok = task.buttons.iter().find(|b| b.0 == IDOK).unwrap().1;
    let cancel = task.buttons.iter().find(|b| b.0 == IDCANCEL).unwrap().1;
    let name = |hwnd: u32| if hwnd == ok { "OK" } else if hwnd == cancel { "Cancel" } else if hwnd == content { "content" } else if hwnd == footer { "footer" } else { "?" };
    let state = |ctx: &ApiContext| -> (String, Option<usize>) {
        let focus = ctx.shared.borrow().gui.focus_hwnd;
        let link = crate::win32::syslink::focused_link(ctx, focus);
        (name(focus).to_string(), link)
    };
    let key = |ctx: &ApiContext, p: &mut Program, vk: u32, shift: bool| {
        ctx.shared.borrow_mut().gui.keys[0x10] = if shift { 0x80 } else { 0 };
        let focus = ctx.shared.borrow().gui.focus_hwnd;
        // (A 64-bit MSG: hwnd, message, wParam, lParam 8 apart.)
        p.write_bytes(0x5_0000, &[0; 48]).unwrap();
        for (k, value) in [focus, 0x0100, vk, 1].into_iter().enumerate() {
            p.write_u32(0x5_0000 + 8 * k as u32, value).unwrap();
        }
        controls::is_dialog_message_for(ctx, p, dialog, 0x5_0000);
        ctx.shared.borrow_mut().gui.keys[0x10] = 0;
    };
    user::set_focus(&ctx, &mut p, ok);
    let mut seen = vec![state(&ctx)];
    for _ in 0..6 {
        key(&ctx, &mut p, 0x09, false);
        seen.push(state(&ctx));
    }
    let walk = |names: &[(&str, Option<usize>)]| names.iter().map(|&(n, l)| (n.to_string(), l)).collect::<Vec<_>>();
    assert_eq!(seen, walk(&[("OK", None), ("Cancel", None), ("footer", Some(0)), ("content", Some(0)), ("content", Some(1)), ("content", Some(2)), ("OK", None)]));
    // Shift+Tab: in through the content's first link, which goes back
    // out.
    key(&ctx, &mut p, 0x09, true);
    let mut seen = vec![state(&ctx)];
    for _ in 0..4 {
        key(&ctx, &mut p, 0x09, true);
        seen.push(state(&ctx));
    }
    assert_eq!(seen, walk(&[("content", Some(0)), ("footer", Some(0)), ("Cancel", None), ("OK", None), ("content", Some(0))]));
    // What the SysLink answers WM_GETDLGCODE with a key's MSG on each
    // link (round 991's plain dialog: Tab 102 102 100, Shift+Tab 100
    // 102 102, Return 104, a WM_CHAR 102, no MSG 100).
    user::set_focus(&ctx, &mut p, content);
    let code = |ctx: &ApiContext, p: &mut Program, message: u32, vk: u32, shift: bool| -> u32 {
        ctx.shared.borrow_mut().gui.keys[0x10] = if shift { 0x80 } else { 0 };
        p.write_bytes(0x5_0000, &[0; 48]).unwrap();
        for (k, value) in [content, message, vk].into_iter().enumerate() {
            p.write_u32(0x5_0000 + 8 * k as u32, value).unwrap();
        }
        let answer = user::send(ctx, p, content, 0x0087, vk, 0x5_0000);
        ctx.shared.borrow_mut().gui.keys[0x10] = 0;
        answer
    };
    let mut codes = Vec::new();
    for _ in 0..3 {
        codes.push((code(&ctx, &mut p, 0x100, 0x09, false), code(&ctx, &mut p, 0x100, 0x09, true), code(&ctx, &mut p, 0x100, 0x0D, false), code(&ctx, &mut p, 0x102, 0x09, false), user::send(&ctx, &mut p, content, 0x0087, 0, 0)));
        user::send(&ctx, &mut p, content, 0x0100, 0x09, 0);
    }
    assert_eq!(codes, [(0x102, 0x100, 0x104, 0x102, 0x100), (0x102, 0x102, 0x104, 0x102, 0x100), (0x100, 0x102, 0x104, 0x102, 0x100)]);
    // Return on each link: TDN_HYPERLINK_CLICKED, the dialog open.
    for (presses, href) in [(0, "foot"), (1, "one"), (2, "two"), (3, "")] {
        user::set_focus(&ctx, &mut p, cancel);
        for _ in 0..=presses {
            key(&ctx, &mut p, 0x09, false);
        }
        p.seen.clear();
        key(&ctx, &mut p, 0x0D, false);
        assert_eq!((p.seen.as_slice(), p.hrefs.pop().as_deref(), result(&ctx, dialog)), (&[(TDN_HYPERLINK_CLICKED, 0)][..], Some(href), None), "{href}");
    }
}

/// #960: with TDF_ENABLE_HYPERLINKS the content and the footer are
/// SysLinks of their markup (LWS_TRANSPARENT), and a link pressed and
/// let go tells the callback TDN_HYPERLINK_CLICKED with its href, ""
/// without one (`taskdlg.c` round 959, run 50496667160, dialog 900).
#[test]
fn a_hyperlink_clicked_tells_the_callback_its_href() {
    use crate::win32::syslink::{LM_HITTEST, LWS_TRANSPARENT};
    let (ctx, mut p) = program(8);
    let content = "See <a href=\"one\">the first</a> or <a>the second</a>.";
    let config = Config { flags: TDF_ENABLE_HYPERLINKS, content: units(content), footer: units("A <a href=\"foot\">footer link</a>."), ..guests() };
    let dialog = open(&ctx, &mut p, config);
    let elements = with_task(&ctx, dialog, |t| t.elements).unwrap();
    for (element, markup) in [(elements[0], content), (elements[2], "A <a href=\"foot\">footer link</a>.")] {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(element).unwrap();
        assert_eq!((window.class.as_str(), window.title.as_str(), user::full_style(window) & LWS_TRANSPARENT), ("SysLink", markup, LWS_TRANSPARENT));
    }
    // Where a link is: LM_HITTEST along its first line.
    let spot = |p: &mut Program, link: u32, item: u32| -> u32 {
        for x in 0..400 {
            p.write_bytes(0x4_0000, &[0; 16 + 4280]).unwrap();
            p.write_u32(0x4_0000, x).unwrap();
            p.write_u32(0x4_0004, 3).unwrap();
            if user::send(&ctx, p, link, LM_HITTEST, 0, 0x4_0000) == 1 && p.read_u32(0x4_000C) == Some(item) {
                return (3 << 16) | x;
            }
        }
        panic!("no link {item}");
    };
    for (link, item, href) in [(elements[0], 0, "one"), (elements[0], 1, ""), (elements[2], 0, "foot")] {
        let at = spot(&mut p, link, item);
        p.seen.clear();
        user::send(&ctx, &mut p, link, 0x0201, 1, at);
        assert_eq!(p.seen, [], "a press alone tells nothing");
        user::send(&ctx, &mut p, link, 0x0202, 0, at);
        assert_eq!(p.seen, [(TDN_HYPERLINK_CLICKED, 0)]);
        assert_eq!(p.hrefs.pop().as_deref(), Some(href));
    }
    // Let go elsewhere: nothing.
    let (first, second) = (spot(&mut p, elements[0], 0), spot(&mut p, elements[0], 1));
    p.seen.clear();
    user::send(&ctx, &mut p, elements[0], 0x0201, 1, first);
    user::send(&ctx, &mut p, elements[0], 0x0202, 0, second);
    assert_eq!(p.seen, []);
}

/// Round 20 of #2028: a WM_NOTIFY whose NMLINK (x64: hwndFrom 0, code 16,
/// iLink 28) is above 4 GiB is read there, as one below is; the decoy at
/// its low half (link 1's) is not read, and stays.
#[test]
fn a_link_notification_above_4_gib_is_read_whole() {
    use crate::win32::nt6::testing::High;
    let (ctx, mut p) = program(8);
    let content = "See <a href=\"one\">the first</a> or <a href=\"two\">the second</a>.";
    let dialog = open(&ctx, &mut p, Config { flags: TDF_ENABLE_HYPERLINKS, content: units(content), ..guests() });
    let link = with_task(&ctx, dialog, |t| t.elements[0]).unwrap();
    let nmlink = |item: u32| {
        let mut bytes = vec![0u8; 64];
        bytes[..4].copy_from_slice(&link.to_le_bytes());
        bytes[16..20].copy_from_slice(&crate::win32::syslink::NM_CLICK.to_le_bytes());
        bytes[28..32].copy_from_slice(&item.to_le_bytes());
        bytes
    };
    for at in [0x3_0000u64, 0x8_0003_0000] {
        let mut m = High::new();
        m.write_bytes_at(0x3_0000, &nmlink(1)).unwrap();
        m.write_bytes_at(at, &nmlink(0)).unwrap();
        crate::win32::x64::with_whole(&ctx, &[u64::from(WM_NOTIFY), 0, at], || task_proc(&ctx, &mut m, dialog, WM_NOTIFY, 0, at as u32));
        let told: Vec<(u64, Vec<u64>)> = m.low.calls.iter().filter(|(func, _)| *func == CALLBACK).cloned().collect();
        assert_eq!(told.len(), 1, "{at:#x}");
        assert_eq!(told[0].1[1], u64::from(TDN_HYPERLINK_CLICKED), "{at:#x}");
        assert_eq!(unicode::read_wstr_at(&mut m, told[0].1[3]), units("one"), "{at:#x}");
        if at != 0x3_0000 {
            assert_eq!(m.read_bytes_at(0x3_0000, 64), Some(nmlink(1)), "the decoy");
        }
    }
}

/// #961: a page navigated to with a default radio button has it
/// chosen, but its callback is not told so (`taskdlg.c` round 959,
/// run 50496667160, dialog 901: TDN_DIALOG_CONSTRUCTED, TDN_NAVIGATED
/// and nothing of the radio button, which the dialog returns).
#[test]
fn a_page_navigated_to_does_not_tell_of_its_default_radio_button() {
    let (ctx, mut p) = program(8);
    let dialog = open(&ctx, &mut p, guests());
    let radios = vec![(201, units("One")), (202, units("Two")), (203, units("Three"))];
    p.seen.clear();
    navigate(&ctx, &mut p, dialog, Config { radios, default_radio: 203, callback: CALLBACK, data: DATA, ..Config::default() });
    task_proc(&ctx, &mut p, dialog, NAVIGATED, 0, 0);
    assert_eq!(p.seen, [(TDN_DIALOG_CONSTRUCTED, 0), (TDN_NAVIGATED, 0)]);
    assert_eq!(with_task(&ctx, dialog, |t| t.radio), Some(203));
}
