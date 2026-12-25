//! `powerreq` against what Windows answered `vsc2197.c power` and `ppow`
//! (`testdata/vsc2197-windows.txt`; Server 2025 and 2022, x86 and x64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{call, last_error, wide, x64, x86, Sparse};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/vsc2197-windows.txt");

fn windows(version: &str, bits: &str, section: &str, case: &str) -> String {
    let prefix = format!("{version} {bits} {section} {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string()
}

const CONTEXT: u32 = 0x1000;
const TEXT: u32 = 0x1100;
const EMPTY: u32 = 0x1200;
const OUT: u32 = 0x1300;
const PARAMS: u32 = 0x1400;

/// A REASON_CONTEXT of `version` and `flags`, its simple string `text`.
fn context(m: &mut Sparse, version: u32, flags: u32, text: u32) -> u64 {
    m.write_u32(CONTEXT, version).unwrap();
    m.write_u32(CONTEXT + 4, flags).unwrap();
    m.write_ptr(CONTEXT + 8, u64::from(text)).unwrap();
    u64::from(CONTEXT)
}

/// PowerCreateRequest's answer as the probe prints it.
fn create(ctx: &ApiContext, m: &mut Sparse, context: u64) -> (u64, String) {
    ctx.shared.borrow_mut().last_error = 0;
    let handle = call(ctx, m, "PowerCreateRequest", &[context]);
    let invalid = if m.ptr_size() == 8 { u64::MAX } else { u64::from(u32::MAX) };
    let what = if handle == invalid { "invalid" } else { "handle" };
    (handle, format!("ret {what} err {}", last_error(ctx)))
}

fn change(ctx: &ApiContext, m: &mut Sparse, name: &str, handle: u64, kind: u64) -> String {
    ctx.shared.borrow_mut().last_error = 0;
    let r = call(ctx, m, name, &[handle, kind]);
    format!("ret {r} err {}", last_error(ctx))
}

#[test]
fn power_requests_count_their_sets_and_clears_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        m.write_bytes(TEXT, &wide("otw probe")).unwrap();
        m.write_bytes(EMPTY, &wide("")).unwrap();
        for version in ["2025", "2022"] {
            let w = |case: &str| windows(version, bits, "power", case);
            let reason = context(&mut m, 0, 1, TEXT);
            let (handle, text) = create(&ctx, &mut m, reason);
            assert_eq!(format!("{text} aligned4 {}", u32::from(handle % 4 == 0)), w("create"));
            let (set, clear) = ("PowerSetRequest", "PowerClearRequest");
            assert_eq!(change(&ctx, &mut m, clear, handle, 0), w("clear-unset"));
            assert_eq!(change(&ctx, &mut m, set, handle, 0), w("set-display"));
            assert_eq!(change(&ctx, &mut m, set, handle, 0), w("set-display-again"));
            assert_eq!(change(&ctx, &mut m, clear, handle, 0), w("clear-display"));
            assert_eq!(change(&ctx, &mut m, clear, handle, 0), w("clear-display-2"));
            assert_eq!(change(&ctx, &mut m, clear, handle, 0), w("clear-display-3"));
            assert_eq!(change(&ctx, &mut m, set, handle, 1), w("set-system"));
            assert_eq!(change(&ctx, &mut m, set, handle, 2), w("set-awaymode"));
            assert_eq!(change(&ctx, &mut m, set, handle, 3), w("set-execution"));
            assert_eq!(change(&ctx, &mut m, set, handle, 4), w("set-4"));
            assert_eq!(change(&ctx, &mut m, set, handle, 5), w("set-5"));
            assert_eq!(change(&ctx, &mut m, clear, handle, 4), w("clear-4"));
            assert_eq!(change(&ctx, &mut m, set, 0, 0), w("set-null"));
            assert_eq!(change(&ctx, &mut m, clear, 0, 0), w("clear-null"));
            // CloseHandle closes it; then it is no handle.
            assert!(is_request(&ctx.shared.borrow(), handle as u32));
            assert!(close(&ctx, handle as u32));
            assert!(!is_request(&ctx.shared.borrow(), handle as u32));
            assert_eq!(change(&ctx, &mut m, set, handle, 0), w("set-closed"));
            for (version_field, flags, text, case) in [
                (1, 1, TEXT, "create-version1"),
                (0, 0, TEXT, "create-flags0"),
                (0, 3, TEXT, "create-flags-both"),
                (0, 0x8000_0001, TEXT, "create-flags-high"),
                (0, 1, 0, "create-null-string"),
                (0, 1, EMPTY, "create-empty-string"),
            ] {
                let reason = context(&mut m, version_field, flags, text);
                assert_eq!(create(&ctx, &mut m, reason).1, w(case), "{case}");
            }
            assert_eq!(create(&ctx, &mut m, 0).1, w("create-null"));
        }
    }
}

/// PowerRegisterSuspendResumeNotification's answer: (code, handle).
fn register(ctx: &ApiContext, m: &mut Sparse, flags: u64) -> (u64, u64) {
    m.write_ptr(OUT, 0x1234).unwrap();
    ctx.shared.borrow_mut().last_error = 0;
    let r = call(ctx, m, "PowerRegisterSuspendResumeNotification", &[flags, u64::from(PARAMS), u64::from(OUT)]);
    (r, m.read_ptr(OUT).unwrap())
}

fn unregister(ctx: &ApiContext, m: &mut Sparse, handle: u64) -> String {
    ctx.shared.borrow_mut().last_error = 0;
    let r = call(ctx, m, "PowerUnregisterSuspendResumeNotification", &[handle]);
    format!("ret {r} err {}", last_error(ctx))
}

#[test]
fn suspend_notifications_register_and_unregister_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        for version in ["2025", "2022"] {
            let w = |case: &str| windows(version, bits, "ppow", case);
            let (r, h) = register(&ctx, &mut m, 2);
            let set = u32::from(h != 0x1234 && h != 0);
            assert_eq!(format!("ret {r} handle-set {set} aligned8 {} err {}", u32::from(h % 8 == 0), last_error(&ctx)), w("callback"));
            let (r, h2) = register(&ctx, &mut m, 2);
            assert_eq!(format!("ret {r} differs {} err {}", u32::from(h2 != h), last_error(&ctx)), w("callback-2"));
            assert_eq!(unregister(&ctx, &mut m, h), w("unreg"));
            assert_eq!(unregister(&ctx, &mut m, h), w("unreg-again"));
            assert_eq!(unregister(&ctx, &mut m, 0), w("unreg-null"));
            assert_eq!(unregister(&ctx, &mut m, h2), w("unreg-2"));
            for (flags, case) in [(1, "flags-1"), (4, "flags-4")] {
                let (r, h) = register(&ctx, &mut m, flags);
                assert_eq!(format!("ret {r} handle-kept {} err {}", u32::from(h == 0x1234), last_error(&ctx)), w(case));
            }
            // USER32's handles and powrprof's are the same kind.
            let user32 = crate::win32::powernotify::register_suspend(&ctx);
            assert_eq!(unregister(&ctx, &mut m, user32), w("unreg-user32-handle"));
            let (_, h) = register(&ctx, &mut m, 2);
            assert!(crate::win32::powernotify::unregister_suspend(&ctx, h));
            assert_eq!(unregister(&ctx, &mut m, h), w("unreg-after-user32"));
        }
    }
}
