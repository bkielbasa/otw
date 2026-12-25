//! The DDE lParam packing, DdeCmpStringHandles, GetListBoxInfo,
//! OemKeyScan, BroadcastSystemMessage, SetWindowsHook/UnhookWindowsHook
//! and ImmDisableIME against Windows' answers to `gui2261.c`
//! (testdata/gui2261-windows-x64.txt; x86's the same but for a packed
//! block's size, two pointers), as a 32-bit and a 64-bit program call
//! them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, c_hex, error_after, field, gui2261, Sparse, GUI2261};
use super::{broadcast_check, oem_key, per_column};
use crate::win32::{ApiContext, GuestMemory};

const U32: &str = "USER32.dll";
const LOW: u32 = 0x2000;
const HIGH: u32 = 0x2010;
const RECIPIENTS: u32 = 0x2100;
const INFO: u32 = 0x2200;
const WH_CBT: u32 = 5;
const PROCEDURE: u32 = 0x0040_1000;
const SECOND: u32 = 0x0040_2000;

fn kind(lparam: u32, low: u32, high: u32) -> &'static str {
    if lparam == (high << 16 | low) {
        "the-two-words"
    } else if lparam == high {
        "the-high"
    } else {
        "memory"
    }
}

fn unpacked(ctx: &ApiContext, m: &mut Sparse, message: u32, lparam: u32) -> String {
    let _ = m.write_bytes(LOW, &[0x55; 32]);
    let ok = api(ctx, m, U32, "UnpackDDElParam", &[message, lparam, LOW, HIGH]);
    format!("unpack={ok} lo={} hi={}", c_hex(m.read_u32(LOW).unwrap().into()), c_hex(m.read_u32(HIGH).unwrap().into()))
}

#[test]
fn a_dde_messages_two_values_are_packed_as_windows_packs_them() {
    let messages = [("INITIATE", 0x3E0), ("TERMINATE", 0x3E1), ("ADVISE", 0x3E2), ("UNADVISE", 0x3E3), ("ACK", 0x3E4), ("DATA", 0x3E5), ("REQUEST", 0x3E6), ("POKE", 0x3E7), ("EXECUTE", 0x3E8), ("0", 0), ("WM_USER", 0x400)];
    for (ctx, mut m) in both() {
        for (name, message) in messages {
            let windows = gui2261(&format!("dde Pack {name}"));
            let lparam = api(&ctx, &mut m, U32, "PackDDElParam", &[message, 0x1234, 0x5678]);
            let packed = kind(lparam, 0x1234, 0x5678);
            assert_eq!(packed, windows.split(' ').next().unwrap(), "{name}");
            let first = unpacked(&ctx, &mut m, message, lparam);
            let again = api(&ctx, &mut m, U32, "ReuseDDElParam", &[lparam, message, message, 0x1111, 0x2222]);
            let reused = if packed == "memory" && again == lparam { "same" } else { kind(again, 0x1111, 0x2222) };
            let second = unpacked(&ctx, &mut m, message, again);
            let (freed, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "FreeDDElParam", &[message, again]));
            let line = format!("{first} reuse={reused} {} free={freed} error={error}", &second["unpack=1 ".len()..]);
            assert_eq!(line, &windows[windows.find("unpack=").unwrap()..], "{name}");
        }
        // A packed message's lParam of 0 holds nothing.
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "UnpackDDElParam", &[0x3E4, 0, LOW, HIGH]));
        assert_eq!(format!("{ok} lo={} hi={} error={error}", m.read_u32(LOW).unwrap(), m.read_u32(HIGH).unwrap()), gui2261("dde Unpack ACK zero"));
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "FreeDDElParam", &[0x3E4, 0]));
        assert_eq!(format!("{ok} error={error}"), gui2261("dde Free ACK zero"));
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "FreeDDElParam", &[0x3E8, 0x1234]));
        assert_eq!(format!("{ok} error={error}"), gui2261("dde Free EXECUTE any"));
        // An EXECUTE's lParam reused for an ACK is packed anew.
        let again = api(&ctx, &mut m, U32, "ReuseDDElParam", &[0x5678, 0x3E8, 0x3E4, 0x1111, 0x2222]);
        let line = format!("{} {} free={}", kind(again, 0x1111, 0x2222), &unpacked(&ctx, &mut m, 0x3E4, again)["unpack=1 ".len()..], api(&ctx, &mut m, U32, "FreeDDElParam", &[0x3E4, again]));
        assert_eq!(line, gui2261("dde Reuse EXECUTE-to-ACK"));
    }
}

#[test]
fn string_handles_compare_as_numbers_and_no_conversation_is_known() {
    for (ctx, mut m) in both() {
        // Handles as DDEML gave them: "abc" before "abd" before "zebra".
        let (abc, abd, zebra) = (0xC001, 0xC002, 0xC003);
        let mut compare = |a: u32, b: u32| api(&ctx, &mut m, U32, "DdeCmpStringHandles", &[a, b]) as i32;
        let line = format!(
            "same={} other-case={} abc-abd={} abd-abc={} abd-zebra={} zebra-abd={} null-abc={} abc-null={} nulls={}",
            compare(abc, abc),
            compare(abc, abc),
            compare(abc, abd),
            compare(abd, abc),
            compare(abd, zebra),
            compare(zebra, abd),
            compare(0, abc),
            compare(abc, 0),
            compare(0, 0)
        );
        assert_eq!(line, gui2261("dde DdeCmpStringHandles"));
        assert_eq!(gui2261("dde handles"), "other-case-same=1 again-same=1 abd-above-abc=1 zebra-above-abd=1");
        assert!(gui2261("dde DdeQueryConvInfo unknown").starts_with(&format!("{} ", api(&ctx, &mut m, U32, "DdeQueryConvInfo", &[0x1234, 0, LOW]))));
    }
}

#[test]
fn a_list_box_answers_its_items_or_the_items_in_a_column() {
    let mut boxes = 0;
    for line in GUI2261.lines().filter(|l| l.starts_with("listbox ") && l.contains(" client=")) {
        let info: u32 = field(line, "info").parse().unwrap();
        if line.starts_with("listbox plain") {
            assert_eq!(info.to_string(), field(line, "count"), "{line}");
        } else {
            let height: i32 = field(line, "client").split(',').nth(1).unwrap().parse().unwrap();
            assert_eq!(info, per_column(height, field(line, "item-height").parse().unwrap()), "{line}");
        }
        boxes += 1;
    }
    assert_eq!(boxes, 9);
    for (ctx, mut m) in both() {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, class: "Button".into(), ..Default::default() });
        for (case, window) in [("button", 0x30), ("null", 0), ("unknown", 0x7777)] {
            let (info, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "GetListBoxInfo", &[window]));
            assert_eq!(format!("info={info} error={error}"), gui2261(&format!("listbox {case}")), "{case}");
        }
    }
}

#[test]
fn oem_key_scan_is_the_keys_scan_code_and_its_shift_state() {
    let keys: Vec<(u32, &str)> = GUI2261.lines().filter_map(|l| l.strip_prefix("oemkey ")).filter_map(|l| Some((u32::from_str_radix(l.split_once(": ")?.0, 16).ok()?, l))).filter(|(_, l)| l.contains(" vkscan=")).collect();
    assert_eq!(keys.len(), 256);
    let hex = |text: &str| u32::from_str_radix(text, 16).unwrap();
    for &(oem, line) in &keys {
        let windows = hex(line.split_once(": ").unwrap().1.split(' ').next().unwrap());
        // The control pictures (0x01-0x1F) have no key though their
        // characters could; else as VkKeyScan and MapVirtualKey say.
        if !(1..0x20).contains(&oem) {
            assert_eq!(oem_key(hex(field(line, "vkscan")), hex(field(line, "vsc"))), windows, "{line}");
        }
    }
    for (ctx, mut m) in both() {
        let mut other = Vec::new();
        for &(oem, line) in &keys {
            let windows = hex(line.split_once(": ").unwrap().1.split(' ').next().unwrap());
            let got = api(&ctx, &mut m, U32, "OemKeyScan", &[oem]);
            if got != windows {
                other.push(format!("{got:08x} for {line}"));
            }
        }
        assert!(other.is_empty(), "{other:#?}");
        // Only the low byte is read.
        assert_eq!(api(&ctx, &mut m, U32, "OemKeyScan", &[0x1241]), api(&ctx, &mut m, U32, "OemKeyScan", &[0x41]));
    }
}

#[test]
fn a_broadcast_checks_its_flags_and_recipients_first() {
    assert_eq!(broadcast_check(0, Some(8)), Ok(8));
    assert_eq!(broadcast_check(0, Some(0)), Ok(0xF));
    assert_eq!(broadcast_check(0, None), Ok(0xF));
    assert_eq!(broadcast_check(0, Some(1)), Err((u32::MAX, None)));
    assert_eq!(broadcast_check(0, Some(0xFFFF_FFF0)), Err((0, Some(87))));
    assert_eq!(broadcast_check(0x8000_0000, Some(8)), Err((0, Some(87))));
    for (ctx, mut m) in both() {
        let mut broadcast = |m: &mut Sparse, flags: u32, recipients: u32, message: u32| {
            let _ = m.write_bytes(RECIPIENTS, &recipients.to_le_bytes());
            let (answer, error) = error_after(&ctx, || api(&ctx, m, U32, "BroadcastSystemMessageA", &[flags, RECIPIENTS, message, 0, 0]) as i32);
            format!("{answer} error={error} recipients={}->{} ", c_hex(recipients.into()), c_hex(m.read_u32(RECIPIENTS).unwrap().into()))
        };
        assert!(gui2261("broadcast A recipients-0xfffffff0").starts_with(&broadcast(&mut m, 0, 0xFFFF_FFF0, 0x8001)));
        assert!(gui2261("broadcast A vxds").starts_with(&broadcast(&mut m, 0, 1, 0x8001)));
        assert!(gui2261("broadcast A flags-0x80000000").starts_with(&broadcast(&mut m, 0x8000_0000, 8, 0x8001)));
        // (Windows' last error of 0 there is its own.)
        assert_eq!(broadcast(&mut m, 0, 8, 0).replace("48879", "0"), gui2261("broadcast A message-WM_NULL")[..broadcast(&mut m, 0, 8, 0).len() - 4]);
        // No recipients named: all of them, written back. (The runner's
        // other programs refused the message, error 5; here none do.)
        assert!(broadcast(&mut m, 0, 0, 0x8001).ends_with("recipients=0->0xf "));
        assert!(gui2261("broadcast A all-components").ends_with("recipients=0->0xf seen=1 after-pump=1"));
        // A BSMINFO of another size is refused.
        let _ = m.write_bytes(INFO, &[4, 0, 0, 0]);
        let _ = m.write_bytes(RECIPIENTS, &8u32.to_le_bytes());
        let (answer, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "BroadcastSystemMessageExW", &[0, RECIPIENTS, 0x8001, 0, 0, INFO]));
        assert_eq!(format!("{answer} error={error}"), gui2261("broadcast ExW info-size-4"));
    }
}

#[test]
fn set_windows_hook_answers_the_hook_before_and_unhook_takes_the_procedure() {
    for (ctx, mut m) in both() {
        let shown = |hook: u32| if hook == 0 { "null".to_string() } else if hook == u32::MAX { "-1".to_string() } else { "handle".to_string() };
        let (first, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "SetWindowsHookA", &[WH_CBT, PROCEDURE]));
        assert_eq!(format!("{} error={error}", shown(first)), gui2261("hook SetWindowsHookA WH_CBT"));
        let second = api(&ctx, &mut m, U32, "SetWindowsHookA", &[WH_CBT, SECOND]);
        assert!(gui2261("hook SetWindowsHookA WH_CBT second").starts_with(&shown(second)));
        assert_eq!(ctx.shared.borrow().gui.hooks.len(), 2);
        assert_eq!(api(&ctx, &mut m, U32, "UnhookWindowsHook", &[WH_CBT, SECOND]).to_string(), gui2261("hook UnhookWindowsHook second"));
        for (case, hook_kind, procedure) in [("other-proc", WH_CBT, SECOND), ("other-kind", 4, PROCEDURE), ("", WH_CBT, PROCEDURE), ("twice", WH_CBT, PROCEDURE)] {
            let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "UnhookWindowsHook", &[hook_kind, procedure]));
            assert_eq!(format!("{ok} error={error}"), gui2261(format!("hook UnhookWindowsHook {case}").trim_end()), "{case}");
        }
        assert!(ctx.shared.borrow().gui.hooks.is_empty());
        for (case, hook_kind, procedure) in [("kind-99", 99, PROCEDURE), ("null-proc", WH_CBT, 0)] {
            let (hook, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "SetWindowsHookA", &[hook_kind, procedure]));
            assert_eq!(format!("{} error={error}", shown(hook)), gui2261(&format!("hook SetWindowsHookA {case}")), "{case}");
        }
    }
}

#[test]
fn imm_disable_ime_takes_this_thread_every_thread_and_no_unknown_one() {
    const IMM: &str = "IMM32.dll";
    for (ctx, mut m) in both() {
        let thread = m.current_thread();
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, IMM, "ImmDisableIME", &[0]));
        assert_eq!(format!("{ok} error={error}"), gui2261("imm ImmDisableIME 0 before-windows"));
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, IMM, "ImmDisableIME", &[u32::MAX]));
        assert_eq!(format!("{ok} error={error}"), gui2261("imm ImmDisableIME -1 before-windows"));
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, IMM, "ImmDisableIME", &[thread]));
        assert_eq!(format!("{ok} error={error}"), gui2261("imm imm ImmDisableIME this-thread"));
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, IMM, "ImmDisableIME", &[0x7FFF_FFF0]));
        assert_eq!(format!("{ok} error={error}"), gui2261("imm imm ImmDisableIME unknown-thread"));
    }
}
