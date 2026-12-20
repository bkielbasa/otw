//! Tests of a task dialog's configuration, its flags and what it answers without a window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{CALLBACK, DATA, Program, guests, program, result, sent, units};

/// #887, as Windows (LABELS6 guest, run 50394543470): the buttons a
/// dialog has (its own first, then OK, Yes, No, Retry, Cancel, Close;
/// OK when none is named), its default button and radio button, and
/// whether closing it cancels it.
#[test]
fn a_task_dialogs_buttons_and_defaults() {
    let ids = |c: &Config| c.all_buttons().iter().map(|b| b.0).collect::<Vec<_>>();
    let none = Config::default();
    assert_eq!(ids(&none), [1], "no button named: OK");
    assert_eq!(none.default_button(), 1);
    assert!(!none.cancellable(), "OK alone: its title bar does not close it");
    let all = Config { common: 0x3F, buttons: vec![(100, units("Mine"))], default_button: 7, ..Config::default() };
    assert_eq!(ids(&all), [100, 1, 6, 7, 4, 2, 8]);
    assert_eq!(all.all_buttons()[2].1, units("&Yes"));
    assert_eq!(all.default_button(), 7);
    assert!(all.cancellable(), "a Cancel button");
    assert_eq!(Config { default_button: 55, ..all.clone() }.default_button(), 100, "a default no button has: the first");
    assert!(Config { flags: TDF_ALLOW_DIALOG_CANCELLATION, ..Config::default() }.cancellable());
    let radios = guests();
    assert_eq!(radios.first_radio(), 201);
    assert_eq!(Config { default_radio: 0, ..radios.clone() }.first_radio(), 200, "the first without a default");
    assert_eq!(Config { flags: TDF_NO_DEFAULT_RADIO_BUTTON, ..radios }.first_radio(), 0);
}

/// #887: TASKDIALOGCONFIG is read in the process's layout, packed (96
/// bytes, or 160 in a 64-bit process), its button arrays too; another
/// cbSize, or no structure, is refused (TaskDialogIndirect's
/// E_INVALIDARG, the button 0, as on Windows).
#[test]
fn a_task_dialogs_configuration_is_read_packed_in_both_layouts() {
    for ptr in [4u32, 8] {
        let (ctx, mut p) = program(ptr);
        const AT: u32 = 0x2_0000;
        let mut at = AT;
        let string = |p: &mut Program, va: u32, text: &str| -> u64 {
            unicode::write_wide(p, va, &units(text), true);
            u64::from(va)
        };
        let strings = [string(&mut p, 0x3_0000, "Title"), string(&mut p, 0x3_0100, "Main"), string(&mut p, 0x3_0200, "See <a href=\"x\">here</a>."), string(&mut p, 0x3_0300, "Verify"), string(&mut p, 0x3_0400, "Footer")];
        let (label_a, label_b, label_r) = (string(&mut p, 0x3_0500, "First"), string(&mut p, 0x3_0600, "Second"), string(&mut p, 0x3_0700, "Radio"));
        // The arrays: (id, text) packed.
        let stride = 4 + ptr;
        for (i, (id, label)) in [(100u32, label_a), (101, label_b)].into_iter().enumerate() {
            let entry = 0x4_0000 + i as u32 * stride;
            p.write_u32(entry, id).unwrap();
            p.write_bytes(entry + 4, &label.to_le_bytes()[..ptr as usize]).unwrap();
        }
        p.write_u32(0x4_1000, 200).unwrap();
        p.write_bytes(0x4_1004, &label_r.to_le_bytes()[..ptr as usize]).unwrap();
        let mut put = |p: &mut Program, value: u64, pointer: bool| {
            let size = if pointer { ptr } else { 4 };
            p.write_bytes(at, &value.to_le_bytes()[..size as usize]).unwrap();
            at += size;
        };
        let fields: [(u64, bool); 24] = [
            (u64::from(config_size(ptr)), false),
            (0x100, true),
            (0x40_0000, true),
            (u64::from(TDF_ENABLE_HYPERLINKS | TDF_VERIFICATION_FLAG_CHECKED), false),
            (0x9, false),
            (strings[0], true),
            (0xFFFF, true),
            (strings[1], true),
            (strings[2], true),
            (2, false),
            (0x4_0000, true),
            (101, false),
            (1, false),
            (0x4_1000, true),
            (200, false),
            (strings[3], true),
            (0, true),
            (strings[0], true),
            (strings[1], true),
            (0xFFFD, true),
            (strings[4], true),
            (CALLBACK, true),
            (DATA, true),
            (250, false),
        ];
        for (value, pointer) in fields {
            put(&mut p, value, pointer);
        }
        assert_eq!(at - AT, config_size(ptr), "{ptr}: packed");
        let config = read_config(&ctx, &mut p, AT).expect("read");
        assert_eq!((config.owner, config.instance, config.flags, config.common, config.icon), (0x100, 0x40_0000, 0x101, 0x9, 0xFFFF));
        assert_eq!(as_shown(&config).content, units("See here."), "TDF_ENABLE_HYPERLINKS: a link's text plain as it is measured");
        assert_eq!(config.content, units("See <a href=\"x\">here</a>."), "the markup kept, for the SysLink");
        assert_eq!((config.title, config.main, config.verification, config.footer), (units("Title"), units("Main"), units("Verify"), units("Footer")));
        assert_eq!(config.buttons, [(100, units("First")), (101, units("Second"))]);
        assert_eq!((config.default_button, config.default_radio), (101, 200));
        assert_eq!(config.radios, [(200, units("Radio"))]);
        assert_eq!(config.callback, CALLBACK);
        assert_eq!((config.expanded_label, config.collapsed_label, config.footer_icon, config.width), (units("Title"), units("Main"), 0xFFFD, 250));
        assert_eq!(config.data, if ptr == 8 { DATA } else { DATA & 0xFFFF_FFFF }, "{ptr}: lpCallbackData pointer-sized");
        // Another cbSize, and no structure.
        p.write_u32(AT, config_size(ptr) - 4).unwrap();
        assert!(read_config(&ctx, &mut p, AT).is_none());
        assert!(read_config(&ctx, &mut p, 0).is_none());
        p.write_u32(0x5_0000, 77).unwrap();
        let outcome = dispatch(&ctx, &mut p, "TaskDialogIndirect", &[AT, 0x5_0000, 0, 0]).unwrap();
        assert_eq!(outcome.value, E_INVALIDARG);
        assert_eq!(p.memory.read_u32(0x5_0000), Some(0), "the button 0");
        assert_eq!(dispatch(&ctx, &mut p, "TaskDialogIndirect", &[0, 0, 0, 0]).unwrap().value, E_INVALIDARG);
    }
}

#[test]
fn hyperlink_marks_are_taken_out_of_a_text() {
    assert_eq!(without_links(&units("a <a>b</a> c <A HREF=\"http://x\">d</A> < e > <b>")), units("a b c d < e > <b>"));
    assert_eq!(without_links(&units("x <a href")), units("x <a href"), "a mark never closed stays");
}

/// #961: both progress bar flags make a marquee (dialog 903:
/// PBS_MARQUEE).
#[test]
fn both_progress_bar_flags_make_a_marquee() {
    let both = Config { flags: TDF_SHOW_PROGRESS_BAR | TDF_SHOW_MARQUEE_PROGRESS_BAR, ..Config::default() };
    assert_eq!(both.bar(), Some(true));
    assert_eq!(Config { flags: TDF_SHOW_PROGRESS_BAR, ..Config::default() }.bar(), Some(false));
    assert_eq!(Config { flags: TDF_SHOW_MARQUEE_PROGRESS_BAR, ..Config::default() }.bar(), Some(true));
}

#[test]
fn a_task_dialogs_flags_and_messages_are_windows() {
    assert_eq!(styles(&Config::default()), (0x96C0_0284 & !user::WS_VISIBLE, 0x0001_0101));
    assert_eq!(styles(&Config { common: 0x8, ..Config::default() }).0, 0x96C8_0284 & !user::WS_VISIBLE);
    assert_eq!(styles(&Config { flags: TDF_CAN_BE_MINIMIZED, ..Config::default() }).0, 0x96CA_0284 & !user::WS_VISIBLE);
    assert_eq!(styles(&Config { flags: TDF_RTL_LAYOUT, ..Config::default() }).1, 0x0041_0101);

    let (ctx, mut p) = program(4);
    let owner = user::create_window(&ctx, &mut p, user::CreateParams { class: "Static".into(), style: user::WS_POPUP, x: 400, y: 300, width: 500, height: 400, ..user::CreateParams::default() });
    let dialog = open(&ctx, &mut p, Config { owner, flags: TDF_POSITION_RELATIVE_TO_WINDOW | TDF_USE_HICON_MAIN | TDF_USE_HICON_FOOTER, icon: 0x1234, footer: units("The footer"), footer_icon: 0x5678, ..guests() });
    {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(dialog).unwrap();
        let (l, t, _, _) = user::nc_insets_for(window.style, window.ex_style, false);
        assert_eq!((window.x, window.y), (400 + (500 - window.width) / 2 - l, 300 + (400 - window.height) / 2 - t));
        let task = &shared.gui.ext.get::<TaskDialogs>().0[&dialog];
        assert_eq!(task.icons, (0x1234, 0x5678), "the icons' handles");
        assert_eq!(task.plan.icon.map(|r| r.width()), Some(32));
        assert!(task.plan.footer_icon.is_some());
    }
    p.seen.clear();
    assert_eq!(sent(&ctx, &mut p, dialog, WM_HELP, 0, 0), 0);
    assert_eq!(p.seen, [(TDN_HELP, 0)]);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_ENABLE_BUTTON, 100, 0), 0);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE, 100, 1), 0);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_UPDATE_ICON, 0, 0), 0);
    assert_eq!(with_task(&ctx, dialog, |t| (t.icons.0, t.plan.icon)), Some((0, None)), "the main icon taken away");
    let button = with_task(&ctx, dialog, |t| t.buttons[0].1).unwrap();
    assert!(ctx.shared.borrow().gui.window(button).unwrap().disabled, "still off in the dialog laid out again");
    let height = |ctx: &ApiContext| ctx.shared.borrow().gui.window(dialog).unwrap().height;
    let before = height(&ctx);
    unicode::write_wide(&mut p, 0x2_0000, &units(&"A much longer content than the dialog had before. ".repeat(6)), true);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_ELEMENT_TEXT, 0, 0x2_0000), 0);
    assert!(height(&ctx) > before, "{} > {before}", height(&ctx));
    let grown = height(&ctx);
    unicode::write_wide(&mut p, 0x2_0000, &units("Short"), true);
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_UPDATE_ELEMENT_TEXT, 0, 0x2_0000), 0);
    assert_eq!(height(&ctx), grown, "TDM_UPDATE_ELEMENT_TEXT keeps the layout");
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_SET_ELEMENT_TEXT, 7, 0x2_0000), 0);
    p.seen.clear();
    assert_eq!(sent(&ctx, &mut p, dialog, TDM_CLICK_BUTTON, 100, 0), 0);
    assert_eq!(p.seen, [(TDN_BUTTON_CLICKED, 100)]);
    assert_eq!(result(&ctx, dialog), Some(100));
    finish(&ctx, &mut p, dialog);
}

/// #906: TaskDialogIndirect leaves *pnRadioButton as it was when no
/// radio button is chosen (`taskdlg.c`, run 50482663237: 77 stays
/// with no radio buttons and with TDF_NO_DEFAULT_RADIO_BUTTON).
#[test]
fn no_radio_button_chosen_is_not_written() {
    let (ctx, mut p) = program(8);
    const AT: u32 = 0x2_0000;
    p.write_bytes(AT, &[0; 160]).unwrap();
    p.write_u32(AT, 160).unwrap();
    for va in [0x5_0000, 0x5_0004, 0x5_0008] {
        p.write_u32(va, 77).unwrap();
    }
    assert_eq!(dispatch(&ctx, &mut p, "TaskDialogIndirect", &[AT, 0x5_0000, 0x5_0004, 0x5_0008]).unwrap().value, S_OK);
    assert_eq!((p.memory.read_u32(0x5_0000), p.memory.read_u32(0x5_0004), p.memory.read_u32(0x5_0008)), (Some(1), Some(77), Some(0)));
}

/// #887: where nobody can press a button, a task dialog is answered
/// with its default button, its default radio button and its
/// verification flag; TaskDialog writes the button.
#[test]
fn a_headless_task_dialog_is_answered_with_its_defaults() {
    let (ctx, mut p) = program(4);
    assert_eq!(run(&ctx, &mut p, Config { flags: TDF_VERIFICATION_FLAG_CHECKED, callback: 0, ..guests() }), (101, 201, true));
    let outcome = dispatch(&ctx, &mut p, "TaskDialog", &[0, 0, 0, 0, 0, 0x6, 0xFFFF, 0x2_0000]).unwrap();
    assert_eq!(outcome.value, S_OK);
    assert_eq!(p.memory.read_u32(0x2_0000), Some(6), "Yes, the first of Yes and No");
}
