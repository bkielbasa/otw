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
//! (`message_lparam`), and a dialog its parameter from the last argument
//! of the function that makes it.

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
fn a_message_no_call_relays_finds_its_lparam_among_the_calls_arguments() {
    let ctx = ApiContext::default();
    // SetWindowText(window, text): WM_SETTEXT with the text.
    let text = 0x8_0000_1000u64;
    as_call(&ctx, &[HWND, text], || assert_eq!(message_lparam(&ctx, WM_SETTEXT, 0, text as u32), text));
    // A combo box's CB_SETITEMDATA sent on to its list as LB_SETITEMDATA.
    const CB_SETITEMDATA: u64 = 0x0151;
    as_call(&ctx, &[HWND, CB_SETITEMDATA, 3, text], || assert_eq!(message_lparam(&ctx, LB_SETITEMDATA, 3, text as u32), text));
    // No call in progress with a value that does not fit: the low half.
    assert_eq!(message_lparam(&ctx, WM_SETTEXT, 0, 0x1000), 0x1000);
}

#[test]
fn a_dialogs_parameter_is_the_last_argument_of_the_function_that_makes_it() {
    let ctx = ApiContext::default();
    const WM_INITDIALOG: u32 = 0x110;
    // DialogBoxParam(instance, template, owner, procedure, parameter): a
    // module above 4 GiB whose low half is 0, and no parameter.
    as_call(&ctx, &[0x7FF6_0000_0000, 0x7FF6_0000_2000, HWND, 0x7FF6_0000_1000, 0], || {
        assert_eq!(message_params(&ctx, 0x20, WM_INITDIALOG, 0x30, 0), (0x30, 0), "none, not the instance");
    });
    // A parameter with the template's low half.
    as_call(&ctx, &[0x7FF6_0000_0000, 0x7FF6_0000_2000, HWND, 0x7FF6_0000_1000, 0x1_0000_2000], || {
        assert_eq!(message_params(&ctx, 0x20, WM_INITDIALOG, 0x30, 0x2000), (0x30, 0x1_0000_2000));
    });
    // GetOpenFileName(OPENFILENAME): the hook's WM_INITDIALOG gets it.
    as_call(&ctx, &[0x8_0000_4000], || {
        assert_eq!(message_params(&ctx, 0x20, WM_INITDIALOG, 0x30, 0x4000), (0x30, 0x8_0000_4000));
    });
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
