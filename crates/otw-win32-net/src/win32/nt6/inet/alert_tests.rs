//! The security alerts against Windows' (`auth1005.cpp` "w86", run
//! 50518538358: each dialog's client size and its controls' rectangles
//! in the client area, at 96 DPI).

#[allow(unused_imports)]
use crate::platform as std;
use super::*;
use crate::win32::nt6::inet::dialog::{decide, Decision};
use crate::win32::nt6::testing::Sparse;

/// An item's rectangle as Windows gives it: left, top, right, bottom.
fn rect(spec: &Spec, id: u32, nth: usize) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = spec.items.iter().filter(|i| i.id == id).nth(nth).unwrap().rect;
    (x, y, x + w, y + h)
}

#[test]
fn the_errors_with_a_dialog_get_it_whatever_the_flags_and_the_request() {
    for error in [INVALID_CA, CERT_CN_INVALID, CERT_DATE_INVALID, CERT_ERRORS, CERT_REV_FAILED, CERT_REVOKED, MIXED_SECURITY, HTTPS_HTTP_SUBMIT_REDIR, BAD_AUTO_PROXY_SCRIPT, REDIRECT_NEEDS_CONFIRMATION, PROXY_ALERT] {
        for (request, flags) in [(true, 7), (true, 0), (false, 7)] {
            assert_eq!(decide(0x10, request, Some(200), error, flags), Decision::Alert(error), "{error} {flags}");
        }
        assert_eq!(decide(0, true, Some(200), error, 7), Decision::Return(87));
        assert_eq!(decide(0x10, true, Some(200), error, 7 | 8), Decision::Return(0), "NO_UI");
    }
}

#[test]
fn the_other_errors_return_what_windows_does() {
    // (error, with the three flags, with none)
    let measured = [
        (12039, 0, 0),
        (12040, 0, 0),
        (12042, 0, 0),
        (12043, 0, 0),
        (12014, 0, 0),
        (12044, 1223, 1223),
        (12062, 1223, 1223),
        (12053, 120, 120),
        (12056, 0, 1223),
        (12169, 0, 1223),
        (12046, 0, 1223),
        (12054, 0, 1223),
        (12157, 0, 1223),
        (12002, 0, 1223),
        (12007, 0, 1223),
        (5, 0, 1223),
        (0, 0, 1223),
    ];
    for (error, all, none) in measured {
        assert_eq!(decide(0x10, true, Some(200), error, 7), Decision::Return(all), "{error}");
        assert_eq!(decide(0x10, true, Some(200), error, 0), Decision::Return(none), "{error}");
    }
    // A NULL request handle.
    assert_eq!(decide(0x10, false, None, 12014, 7), Decision::Return(87));
    assert_eq!(decide(0x10, false, None, 12044, 7), Decision::Return(87));
    assert_eq!(decide(0x10, false, None, 12043, 7), Decision::Return(0));
    assert_eq!(decide(0x10, false, None, 12039, 7), Decision::Return(0));
}

#[test]
fn going_on_past_a_certificates_problem_ignores_it_from_then_on() {
    assert_eq!([INVALID_CA, CERT_CN_INVALID, CERT_DATE_INVALID].map(ignore_flag), [0x100, 0x1000, 0x2000]);
    assert_eq!(ignore_flag(MIXED_SECURITY), 0);
    // Yes goes on, anything else (No, Escape's IDCANCEL) cancels; for
    // mixed content Yes (id 2) shows only the secure part: cancelled.
    let ca = spec(INVALID_CA).unwrap();
    assert_eq!((result_of(&ca, 1), result_of(&ca, 2)), (0, 1223));
    let mixed = spec(MIXED_SECURITY).unwrap();
    assert_eq!((result_of(&mixed, 1), result_of(&mixed, 2)), (0, 1223));
    let submit = spec(HTTPS_HTTP_SUBMIT_REDIR).unwrap();
    assert_eq!((result_of(&submit, 6), result_of(&submit, 7), result_of(&submit, 2)), (0, 1223, 1223));
}

#[test]
fn the_alerts_are_laid_out_as_windows_lays_them_out() {
    let ca = spec(INVALID_CA).unwrap();
    assert_eq!((ca.title, ca.size, ca.default), ("Security Alert", (489, 150), 2));
    assert_eq!(rect(&ca, ID_ICON, 0), (21, 11, 53, 43));
    assert_eq!(rect(&ca, 0xFFFF, 0), (63, 11, 329, 39));
    assert_eq!(rect(&ca, 0xFFFF, 1), (63, 52, 329, 86));
    assert_eq!(rect(&ca, 1, 0), (68, 104, 143, 127));
    assert_eq!(rect(&ca, 2, 0), (147, 104, 222, 127));
    assert_eq!(rect(&ca, ID_VIEW_CERTIFICATE, 0), (227, 104, 331, 127));
    assert_eq!(rect(&ca, ID_MORE_INFO, 0), (335, 104, 410, 127));
    let cn = spec(CERT_CN_INVALID).unwrap();
    assert_eq!(cn.size, (423, 146));
    assert_eq!(rect(&cn, 0xFFFF, 1), (68, 55, 410, 89));
    assert_eq!(rect(&cn, ID_MORE_INFO, 0), (335, 101, 410, 124));
    let date = spec(CERT_DATE_INVALID).unwrap();
    assert_eq!((date.size, date.default), ((413, 107), 2));
    assert_eq!(rect(&date, ID_ICON, 0), (15, 16, 47, 48));
    assert_eq!(rect(&date, 1, 0), (135, 73, 210, 96));
    assert_eq!(rect(&date, ID_VIEW_CERTIFICATE, 0), (291, 73, 395, 96));
    assert!(date.items.iter().all(|i| i.id != ID_MORE_INFO));
    // Revocation not known: Yes is the default.
    let rev = spec(CERT_REV_FAILED).unwrap();
    assert_eq!((rev.size, rev.default), ((423, 107), 1));
    let errors = spec(CERT_ERRORS).unwrap();
    assert_eq!(errors.size, (378, 276));
    assert_eq!(rect(&errors, 158, 0), (81, 176, 368, 209));
    assert_eq!(rect(&errors, 157, 0), (54, 177, 70, 193));
    assert_eq!(rect(&errors, ID_VIEW_CERTIFICATE, 0), (240, 242, 330, 265));
    let mixed = spec(MIXED_SECURITY).unwrap();
    assert_eq!((mixed.title, mixed.size, mixed.default), ("Security Warning", (450, 137), 2));
    assert_eq!(rect(&mixed, 2, 0), (284, 102, 359, 125));
    assert_eq!(rect(&mixed, ID_MORE_INFO, 0), (11, 102, 98, 125));
    let submit = spec(HTTPS_HTTP_SUBMIT_REDIR).unwrap();
    assert_eq!((submit.size, submit.default), ((336, 143), 7));
    assert_eq!(rect(&submit, 6, 0), (170, 111, 245, 134));
    let redirect = spec(REDIRECT_NEEDS_CONFIRMATION).unwrap();
    assert_eq!((redirect.title, redirect.size, redirect.default), ("Internet Redirection", (339, 153), 6));
    assert_eq!(rect(&redirect, ID_DO_NOT_ASK, 0), (54, 96, 291, 109));
    let script = spec(BAD_AUTO_PROXY_SCRIPT).unwrap();
    assert_eq!((script.title, script.size), ("", (311, 215)));
    assert_eq!(rect(&script, 6, 0), (108, 158, 183, 181));
    // The default button is the only BS_DEFPUSHBUTTON.
    for s in [ca, cn, date, rev, errors, mixed, submit, redirect, script] {
        let defaults: Vec<u32> = s.items.iter().filter(|i| i.class == "Button" && i.style & 0xF == 1).map(|i| i.id).collect();
        assert_eq!(defaults, [s.default], "{}", s.title);
    }
    assert!(spec(CERT_REVOKED).is_none() && spec(PROXY_ALERT).is_none(), "message boxes");
}

#[test]
fn the_answering_buttons_and_cancel_end_the_alert() {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut m = Sparse::new(4);
    let spec = spec(INVALID_CA).unwrap();
    let dialog = create(&ctx, &mut m, 0, &spec);
    assert_ne!(dialog, 0);
    assert!(is_alert(&ctx, dialog));
    for item in &spec.items {
        let control = controls::dialog_item_of(&ctx, dialog, item.id);
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(control).unwrap_or_else(|| panic!("control {}", item.id));
        if item.id != 0xFFFF {
            assert_eq!((window.x, window.y, window.width, window.height), item.rect, "control {}", item.id);
        }
    }
    let result = || ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result;
    command(&ctx, dialog, ID_VIEW_CERTIFICATE, 0);
    command(&ctx, dialog, ID_MORE_INFO, 0);
    assert_eq!(result(), None);
    command(&ctx, dialog, 1, 0);
    assert_eq!(result(), Some(1));
}
