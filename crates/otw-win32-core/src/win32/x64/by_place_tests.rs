//! A whole value is taken by its place, not by its low half (#2365).
//!
//! `x64::whole` gave the first argument of the 64-bit program's call that
//! does not fit 32 bits and has the low half asked for. Two arguments can
//! have the same low half: two pointers 4 GiB apart, or a pointer-sized
//! argument that is 0 or small beside a 32-bit one (a DWORD, an int, a
//! UINT) whose upper half is whatever was in its register or stack slot.
//! CreateThread's flags were taken for the thread's parameter that way
//! (#2307, OpenConsole.exe). Every handler given the program's argument
//! list now takes its argument by its place (`whole_arg`), a window
//! procedure of OTW's its lParam from the message the call relays
//! (`message_lparam`), and a function that sends a message for the
//! program (SetWindowText, a dialog's WM_INITDIALOG) relays it itself,
//! its parameters whole: nothing is found by a low half (#2379).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// What a 32-bit argument's upper half may hold: anything (#2307's was
/// 0x5348).
const STALE: u64 = 0x5348_0000_0000;
const HWND: u64 = 0x10;
const WM_SETTEXT: u32 = 0x000C;
const LB_SETITEMDATA: u32 = 0x019A;

#[test]
fn a_messages_lparam_is_the_relayed_messages_not_a_wparam_with_its_low_half() {
    let ctx = ApiContext::default();
    // SendMessage(window, LB_SETITEMDATA, index, data): an index and a
    // data value 4 GiB apart.
    let (index, data) = (0x1_0000_0042u64, 0x2_0000_0042u64);
    as_call(&ctx, &[HWND, u64::from(LB_SETITEMDATA), index, data], || {
        assert_eq!(message_lparam(&ctx, LB_SETITEMDATA, 0x42, 0x42), data);
    });
    // Data that fits beside such an index: itself.
    as_call(&ctx, &[HWND, u64::from(LB_SETITEMDATA), index, 0x42], || {
        assert_eq!(message_lparam(&ctx, LB_SETITEMDATA, 0x42, 0x42), 0x42);
    });
    // CallWindowProc(procedure, window, message, wParam, lParam): a
    // procedure above 4 GiB with the lParam's low half before them.
    as_call(&ctx, &[0x7_0000_0000, HWND, u64::from(WM_SETTEXT), 0, 0], || {
        assert_eq!(message_lparam(&ctx, WM_SETTEXT, 0, 0), 0, "no text, not the procedure");
    });
}

#[test]
fn a_messages_lparam_is_not_a_32_bit_argument_with_something_in_its_upper_half() {
    let ctx = ApiContext::default();
    // SendDlgItemMessage(dialog, id, message, wParam, lParam): the id is
    // an int.
    as_call(&ctx, &[HWND, STALE | 0x10, u64::from(WM_SETTEXT), 0, 0x10], || {
        assert_eq!(message_lparam(&ctx, WM_SETTEXT, 0, 0x10), 0x10);
    });
    as_call(&ctx, &[HWND, STALE, u64::from(WM_SETTEXT), 0, 0x8_0000_0000], || {
        assert_eq!(message_lparam(&ctx, WM_SETTEXT, 0, 0), 0x8_0000_0000, "the text, not the id");
    });
}

#[test]
fn a_message_no_call_relays_is_otws_own_whatever_low_halves_the_calls_arguments_have() {
    // #2379: the lParam of a message the call does not relay was the
    // first argument of the call above 4 GiB with its low half.
    let ctx = ApiContext::default();
    // SetWindowText(window, text) that did not carry WM_SETTEXT itself:
    // the text OTW sends is the one it was given, narrow.
    let text = 0x8_0000_1000u64;
    as_call(&ctx, &[HWND, text], || assert_eq!(message_lparam(&ctx, WM_SETTEXT, 0, text as u32), 0x1000));
    // SetDlgItemText(dialog, id, text): an id of 0 with something above
    // it and no text is no text.
    as_call(&ctx, &[HWND, STALE, 0], || assert_eq!(message_lparam(&ctx, WM_SETTEXT, 0, 0), 0));
    // A combo box's CB_SETITEMDATA sent on to its list as LB_SETITEMDATA
    // without its parameters: the list's own.
    const CB_SETITEMDATA: u64 = 0x0151;
    as_call(&ctx, &[HWND, CB_SETITEMDATA, 3, text], || assert_eq!(message_lparam(&ctx, LB_SETITEMDATA, 3, text as u32), 0x1000));
    // Carried by its sender, the three whole: by its place.
    as_call(&ctx, &[u64::from(LB_SETITEMDATA), 3, text], || assert_eq!(message_lparam(&ctx, LB_SETITEMDATA, 3, text as u32), text));
    with_whole(&ctx, &[HWND, u64::from(WM_SETTEXT), 0, text], || assert_eq!(message_lparam(&ctx, WM_SETTEXT, 0, text as u32), text));
    // No call in progress with a value that does not fit: the low half.
    assert_eq!(message_lparam(&ctx, WM_SETTEXT, 0, 0x1000), 0x1000);
}

#[test]
fn a_dialogs_parameter_is_the_one_its_wm_initdialog_is_sent_with() {
    // #2379: WM_INITDIALOG's lParam was the last argument of the call in
    // progress, else any argument above 4 GiB, with its low half.
    let ctx = ApiContext::default();
    const WM_INITDIALOG: u32 = 0x110;
    // DialogBoxParam(instance, template, owner, procedure, parameter): a
    // module above 4 GiB whose low half is 0, and no parameter.
    as_call(&ctx, &[0x7FF6_0000_0000, 0x7FF6_0000_2000, HWND, 0x7FF6_0000_1000, 0], || {
        assert_eq!(message_params(&ctx, 0x20, WM_INITDIALOG, 0x30, 0), (0x30, 0), "none, not the instance");
    });
    // A function whose last argument is 32 bits wide (flags, with
    // something above them) and whose parameter fits.
    as_call(&ctx, &[0x7FF6_0000_0000, 0x7FF6_0000_2000, HWND, 0x7FF6_0000_1000, 0x2000, STALE | 0x2000], || {
        assert_eq!(message_params(&ctx, 0x20, WM_INITDIALOG, 0x30, 0x2000), (0x30, 0x2000), "not the flags");
    });
    // The dialog sends it with its parameters whole (a parameter with
    // the template's low half; GetOpenFileName's OPENFILENAME).
    for param in [0x1_0000_2000u64, 0x8_0000_4000] {
        as_call(&ctx, &[u64::from(WM_INITDIALOG), 0x30, param], || {
            assert_eq!(message_params(&ctx, 0x20, WM_INITDIALOG, 0x30, param as u32), (0x30, param));
        });
    }
}

// ── The functions' own arguments ──

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{wide, x64, Calls, HIGH};
use crate::win32::GuestWindow;

/// The low half of `HIGH`, a value of its own.
const LOW: u64 = HIGH & 0xFFFF_FFFF;
const PROC: u32 = 0x0040_1000;
const CALLBACK: u64 = 0x0040_5000;
const WM_USER: u64 = 0x400;

/// A 64-bit program with a window.
fn program() -> (ApiContext, Calls) {
    let (ctx, sparse) = x64();
    let window = GuestWindow { hwnd: HWND as u32, class: "Plain".into(), wndproc: PROC, visible: true, width: 100, height: 100, ..Default::default() };
    ctx.shared.borrow_mut().gui.windows.push(window);
    (ctx, Calls::new(sparse))
}

/// The program's call, as its import makes it.
fn api(ctx: &ApiContext, memory: &mut Calls, dll: &str, name: &str, args: &[u64]) -> u64 {
    let args = crate::kernel::syscall::Args::new(args.to_vec(), true);
    let outcome = call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn a_timers_id_is_not_its_period_with_something_in_its_upper_half() {
    // SetTimer(window, id, period, procedure): the period is a UINT.
    let (ctx, mut memory) = program();
    api(&ctx, &mut memory, "USER32.dll", "SetTimer", &[HWND, 0x42, STALE | 0x42, 0]);
    assert_eq!(ctx.shared.borrow().gui.timers.last().map(|t| t.id), Some(0x42));
    // An id above 4 GiB beside a period with its low half: the id.
    api(&ctx, &mut memory, "USER32.dll", "SetTimer", &[HWND, 0x1_0000_0064, 0x64, 0]);
    assert_eq!(ctx.shared.borrow().gui.timers.last().map(|t| t.id), Some(0x1_0000_0064));
    assert_eq!(api(&ctx, &mut memory, "USER32.dll", "KillTimer", &[HWND, 0x42]), 1);
    assert_eq!(api(&ctx, &mut memory, "USER32.dll", "KillTimer", &[HWND, 0x1_0000_0064]), 1);
    assert!(ctx.shared.borrow().gui.timers.is_empty());
}

#[test]
fn an_enumerations_lparam_is_not_its_callback_4_gib_above_it() {
    let (ctx, mut memory) = program();
    memory.result = 1;
    // EnumWindows(callback, lParam): a callback above 4 GiB and an lParam
    // that is its low half.
    api(&ctx, &mut memory, "USER32.dll", "EnumWindows", &[HIGH, LOW]);
    assert_eq!(memory.calls.last().map(|(_, args)| args.clone()), Some(vec![HWND, LOW]));
    // EnumThreadWindows(thread, callback, lParam): the thread is a DWORD
    // (0, this one's, with something above it), no lParam.
    memory.calls.clear();
    api(&ctx, &mut memory, "USER32.dll", "EnumThreadWindows", &[STALE, CALLBACK, 0]);
    assert_eq!(memory.calls, [(CALLBACK, vec![HWND, 0])]);
    // EnumDisplayMonitors(dc, clip, callback, data).
    memory.calls.clear();
    api(&ctx, &mut memory, "USER32.dll", "EnumDisplayMonitors", &[0, 0, HIGH, LOW]);
    assert_eq!(memory.calls.last().map(|(_, args)| args[3]), Some(LOW));
    // EnumFontFamiliesExW(dc, LOGFONTW, callback, lParam, flags): the
    // flags are a DWORD.
    memory.calls.clear();
    api(&ctx, &mut memory, "GDI32.dll", "EnumFontFamiliesExW", &[0, 0, CALLBACK, 0, STALE]);
    assert!(!memory.calls.is_empty(), "families enumerated");
    assert!(memory.calls.iter().all(|(at, args)| *at == CALLBACK && args[3] == 0), "{:x?}", memory.calls);
    // EnumUILanguagesW(callback, flags, lParam): so are these.
    memory.calls.clear();
    api(&ctx, &mut memory, "KERNEL32.dll", "EnumUILanguagesW", &[CALLBACK, STALE, 0]);
    assert_eq!(memory.calls.last().map(|(at, args)| (*at, args[1])), Some((CALLBACK, 0)));
}

#[test]
fn a_propertys_value_and_an_enumerations_lparam_are_not_another_argument_of_the_call() {
    let (ctx, mut memory) = program();
    let key: u32 = 0x2_0000;
    memory.write_bytes(key, &wide("Mine")).unwrap();
    // SetProp(window, name, value): a name above 4 GiB (nothing there)
    // and a value that is its low half.
    assert_eq!(api(&ctx, &mut memory, "USER32.dll", "SetPropW", &[HWND, 0x1_0000_0000 | u64::from(key), u64::from(key)]), 1);
    assert!(ctx.shared.borrow().gui.window(HWND as u32).unwrap().wide_props.is_empty(), "a value that fits");
    assert_eq!(api(&ctx, &mut memory, "USER32.dll", "SetPropW", &[HWND, u64::from(key), 5]), 1);
    // EnumPropsEx(window, callback, lParam).
    memory.result = 1;
    api(&ctx, &mut memory, "USER32.dll", "EnumPropsExW", &[HWND, HIGH, LOW]);
    let (_, args) = memory.calls.last().cloned().expect("called for the property");
    assert_eq!(args.last(), Some(&LOW), "{args:x?}");
}

#[test]
fn a_message_callbacks_data_is_not_the_messages_wparam() {
    // SendMessageCallback(window, message, wParam, lParam, callback, data).
    let (ctx, mut memory) = program();
    memory.result = 7;
    assert_eq!(api(&ctx, &mut memory, "USER32.dll", "SendMessageCallbackW", &[HWND, WM_USER, 0x1_0000_0033, 0, CALLBACK, 0x33]), 1);
    assert_eq!(memory.calls.last().cloned(), Some((CALLBACK, vec![HWND, WM_USER, 0x33, 7])));
}

#[test]
fn a_result_given_back_whole_is_read_without_taking_it() {
    let ctx = ApiContext::default();
    assert_eq!(give_back(&ctx, 0x1_0000_0042), 0x42);
    assert_eq!(given_back(&ctx, 0x42), 0x1_0000_0042);
    assert_eq!(given_back(&ctx, 0x43), 0x43, "another result: as it is");
    assert_eq!(result_whole(&ctx, 0x42), 0x1_0000_0042, "still there for the call to return");
    assert_eq!(given_back(&ctx, 0x42), 0x42, "taken");
}
