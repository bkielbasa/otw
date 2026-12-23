//! Proxies against what Windows answered (`com1622.c`, run 51330462244,
//! Server 2025 64-bit; Server 2022's 32- and 64-bit runs the same):
//! `testdata/com1622-windows.txt`, replayed with the probe's objects
//! (`apartment_world`). Thread 1 is the object's apartment, thread 2 the
//! caller's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::apartment_world::{iid, World, AUTO, DISPATCH, IIDS, OUT, OUT2, PERSIST};

const OWNER: u32 = 1;
const CALLER: u32 = 2;

/// An object of thread 1's apartment marshalled there (normal, in the
/// process) as `as_iid`, and had by thread 2: the object, what
/// CoUnmarshalInterface answered and gave.
fn handed_over(w: &mut World, owner_sta: bool, caller_sta: bool, as_iid: &str, context: u64) -> (u64, u64, u64) {
    w.apartment(OWNER, owner_sta);
    w.apartment(CALLER, caller_sta);
    w.thread = OWNER;
    let object = w.object();
    let stream = w.stream();
    assert_eq!(w.api("CoMarshalInterface", &[stream, iid(as_iid), object, context, 0, 0]), 0);
    w.rewind(stream);
    w.thread = CALLER;
    w.put(OUT, 0xAAAA);
    let hr = w.api("CoUnmarshalInterface", &[stream, iid(as_iid), OUT]);
    (object, hr, w.get(OUT))
}

fn who(thread: u32) -> &'static str {
    match thread {
        0 => "none",
        OWNER => "owner",
        CALLER => "caller",
        _ => "other",
    }
}

fn relation(w: &World, p: u64, object: u64, me: u64) -> &'static str {
    match p {
        0xAAAA => "untouched",
        0 => "null",
        p if p == me => "self",
        p if w.objects.contains_key(&object) && p >= object && p < object + 0x40 => "obj",
        _ => "other",
    }
}

/// A proxy's method `slot` called by the running thread, the object's
/// apartment carrying it out: its result.
fn method(w: &mut World, proxy: u64, slot: usize, args: &[u64]) -> u64 {
    let mut all = vec![proxy];
    all.extend_from_slice(args);
    w.through(OWNER, &format!("{PREFIX}{slot}"), &all).wide.unwrap()
}

/// What Windows printed for the case, the words `keep` only.
fn windows(prefix: &str, keep: &[&str]) -> String {
    World::windows(prefix).split(' ').filter(|word| !word.contains('=') || keep.iter().any(|k| word.starts_with(&format!("{k}=")))).collect::<Vec<_>>().join(" ")
}

#[test]
fn a_call_through_a_proxy_runs_in_the_objects_apartment() {
    for (label, owner_sta, caller_sta) in [("sta-sta", true, true), ("sta-mta", true, false), ("mta-sta", false, true), ("mta-mta", false, false)] {
        let mut w = World::new(8);
        let (object, hr, p) = handed_over(&mut w, owner_sta, caller_sta, "persist", 3);
        assert_eq!(format!("x {label} unmarshal hr={hr:08x} p={}", relation(&w, p, object, 0)), windows(&format!("x {label} unmarshal"), &["hr", "p"]), "{label}");
        // IPersist::GetClassID through it: on the owner's thread, but in
        // the multithreaded apartment on the caller's (#1669: Windows runs
        // it on a thread of its own there).
        // (The object itself in its own apartment: called directly.)
        let hr = if p == object { crate::win32::nt6::typeinfo::call_method(&mut w, p, 3, &[OUT2]).unwrap() } else { method(&mut w, p, 3, &[OUT2]) };
        let ran = who(w.ran_on(object));
        let expected = windows(&format!("x {label} call"), &["hr", "ran"]);
        if label == "mta-sta" {
            assert_eq!((hr, ran), (0, "caller"), "{label}");
            assert!(expected.contains("ran=other"));
        } else {
            assert_eq!(format!("x {label} call hr={hr:08x} ran={ran}"), expected, "{label}");
        }
    }
}

#[test]
fn a_proxy_counts_its_own_references_and_answers_query_interface_as_on_windows() {
    for (label, owner_sta, caller_sta) in [("sta-sta", true, true), ("sta-mta", true, false), ("mta-sta", false, true)] {
        let mut w = World::new(8);
        let (object, _, p) = handed_over(&mut w, owner_sta, caller_sta, "persist", 3);
        let counts = [method(&mut w, p, 1, &[]), method(&mut w, p, 1, &[]), method(&mut w, p, 2, &[]), method(&mut w, p, 2, &[])];
        assert_eq!(
            format!("x {label} counts addref={},{} release={},{}", counts[0], counts[1], counts[2], counts[3]),
            windows(&format!("x {label} counts"), &["addref", "release"])
        );
        for (name, _) in IIDS.iter().filter(|(n, _)| !n.starts_with("auto")) {
            w.put(OUT, 0xAAAA);
            let hr = method(&mut w, p, 0, &[iid(name), OUT]);
            let got = w.get(OUT);
            let line = format!("x {label} qi {name} hr={hr:08x} p={}", relation(&w, got, object, p));
            // The proxy manager's own interfaces OTW has not (#1670).
            if matches!(*name, "marshal" | "clientsecurity" | "multiqi" | "rpcoptions" | "callfactory" | "proxymanager") {
                assert_eq!(line, format!("x {label} qi {name} hr=80004002 p=null"));
                assert!(windows(&format!("x {label} qi {name} "), &["hr"]).ends_with("hr=00000000"));
            } else {
                assert_eq!(line, windows(&format!("x {label} qi {name} "), &["hr", "p"]), "{label} {name}");
            }
            if hr == 0 {
                method(&mut w, got, 2, &[]);
            }
        }
        // One IUnknown for each of its interfaces, not the proxy had.
        method(&mut w, p, 0, &[iid("unknown"), OUT]);
        let unknown = w.get(OUT);
        method(&mut w, p, 0, &[iid("unknown"), OUT]);
        let again = w.get(OUT);
        method(&mut w, p, 0, &[iid("dispatch"), OUT]);
        let dispatch = w.get(OUT);
        method(&mut w, dispatch, 0, &[iid("unknown"), OUT]);
        let of_dispatch = w.get(OUT);
        assert_eq!(
            format!("x {label} identity unk-twice={} unk-of-dispatch={} unk-is-p={}", u8::from(unknown == again), u8::from(unknown == of_dispatch), u8::from(unknown == p)),
            World::windows(&format!("x {label} identity"))
        );
        // IDispatch's methods through the proxy (on the owner's thread in
        // a single-threaded apartment).
        let count = method(&mut w, dispatch, 3, &[OUT2]);
        let count_ran = who(w.ran_on(object));
        let ids = method(&mut w, dispatch, 5, &[0x100, 0x200, 1, 0, OUT2]);
        let id = w.memory.read_u32(OUT2 as u32).unwrap();
        let invoke = method(&mut w, dispatch, 6, &[7, 0x100, 0, 1, 0, 0, 0, 0]);
        let expected = windows(&format!("x {label} dispatch"), &["hr", "id", "ran"]);
        if owner_sta {
            assert_eq!(format!("x {label} dispatch count hr={count:08x} ran={count_ran} ids hr={ids:08x} id={id} ran=owner invoke hr={invoke:08x} ran=owner"), expected);
        }
        for interface in [unknown, again, dispatch, of_dispatch] {
            method(&mut w, interface, 2, &[]);
        }
        // The last Release: 0, the object's references back to the
        // program's own, at once.
        let left = method(&mut w, p, 2, &[]);
        assert_eq!(format!("x {label} release left={left} refs={}", w.refs(object)), windows(&format!("x {label} release"), &["left", "refs"]));
        assert!(get(&w.ctx, p).is_none(), "the proxy is gone");
    }
}

#[test]
fn the_same_apartment_gets_the_object_itself() {
    let mut w = World::new(8);
    let (object, hr, p) = handed_over(&mut w, false, false, "persist", 3);
    assert_eq!(format!("x mta-mta unmarshal hr={hr:08x} p={}", relation(&w, p, object, 0)), windows("x mta-mta unmarshal", &["hr", "p"]));
    assert_eq!(p, object);
}

#[test]
fn a_call_waits_until_the_apartment_dispatches_its_channel_message() {
    let mut w = World::new(8);
    w.with_channel_window();
    let (object, _, p) = handed_over(&mut w, true, false, "persist", 3);
    // The owner has its channel window, of its thread.
    let hwnd = crate::win32::nt6::apartment::window_of(&w.ctx, OWNER).expect("a channel window");
    let (thread, parent, title) = {
        let shared = w.ctx.shared.borrow();
        let window = shared.gui.window(hwnd).unwrap();
        (window.thread, window.parent, window.title.clone())
    };
    // (HWND_MESSAGE as the parent: no parent window kept.)
    assert_eq!((thread, parent), (OWNER, 0));
    // The call waits (its thread comes off the CPU) until the owner's
    // loop dispatches WM_USER to it: the call has not run when the message
    // is there.
    assert_eq!(w.outcome(&format!("{PREFIX}3"), &[p, OUT2]).wide, Some(0));
    assert_eq!(w.ran_on(object), 0);
    let posted = w.ctx.shared.borrow().gui.posted.iter().any(|m| m.hwnd == hwnd && m.message == crate::win32::nt6::apartment::WM_USER);
    assert!(posted, "WM_USER posted to the channel window");
    let class = w.ctx.shared.borrow().gui.classes.iter().find(|c| c.name == crate::win32::nt6::apartment::CHANNEL_CLASS).map(|c| c.name.clone());
    assert_eq!(
        format!("wait got class={} text={title} msg={:04x} thread=own msgonly=1 ran-before-dispatch=0", class.unwrap(), crate::win32::nt6::apartment::WM_USER),
        World::windows("wait got").split(" ran-after").next().unwrap()
    );
    // Dispatched (the window's procedure on the owner's thread): it ran
    // there, and the call made again has its result.
    w.thread = OWNER;
    let ctx = w.ctx.clone();
    crate::win32::nt6::apartment::call(&ctx, &mut w, crate::win32::nt6::apartment::CHANNEL_PROC, &[u64::from(hwnd), 0x400, 0, 0]);
    assert_eq!(who(w.ran_on(object)), "owner");
    w.thread = CALLER;
    assert_eq!(w.outcome(&format!("{PREFIX}3"), &[p, OUT2]).wide, Some(0));
    assert!(!crate::win32::nt6::apartment::incoming(&w.ctx, OWNER));
}

#[test]
fn a_waiting_single_threaded_apartment_carries_out_calls_into_it() {
    // Thread 2 (an STA) waits for its call into thread 1's; meanwhile
    // thread 3 calls an object of thread 2's: the call runs on thread 2 as
    // it waits (the probe's `pump ... callback ... ran=caller`).
    let mut w = World::new(8);
    let (_, _, p) = handed_over(&mut w, true, true, "persist", 3);
    w.thread = CALLER;
    let mine = w.object();
    let stream = w.stream();
    assert_eq!(w.api("CoMarshalInterface", &[stream, iid("persist"), mine, 3, 0, 0]), 0);
    w.rewind(stream);
    w.thread = 3;
    w.apartment(3, false);
    w.api("CoUnmarshalInterface", &[stream, iid("persist"), OUT]);
    let back = w.get(OUT);
    assert_eq!(w.outcome(&format!("{PREFIX}3"), &[back, OUT2]).wide, Some(0), "waits for thread 2");
    w.thread = CALLER;
    w.outcome(&format!("{PREFIX}3"), &[p, OUT2]);
    assert_eq!(w.ran_on(mine), CALLER, "{}", World::windows("pump sta callback"));
}

#[test]
fn an_apartment_that_ended_fails_its_proxies_calls() {
    let mut w = World::new(8);
    let (object, hr, p) = handed_over(&mut w, true, false, "persist", 3);
    crate::win32::sync::new_thread_handle(&w.ctx, OWNER);
    crate::win32::sync::thread_exited(&w.ctx, OWNER, 0);
    let call = method(&mut w, p, 3, &[OUT2]);
    let qi = method(&mut w, p, 0, &[iid("dispatch"), OUT]);
    let release = method(&mut w, p, 2, &[]);
    assert_eq!(
        format!("dead gone-after unmarshal hr={hr:08x} p={} call hr={call:08x} qi hr={qi:08x} release={release}", relation(&w, p, object, 0)),
        windows("dead gone-after unmarshal", &["hr", "p", "release"])
    );
}

#[test]
fn local_and_other_machine_data_give_a_proxy_in_the_process_too() {
    for context in [0, 2] {
        let mut w = World::new(8);
        let (object, hr, p) = handed_over(&mut w, true, true, "persist", context);
        let call = method(&mut w, p, 3, &[OUT2]);
        assert_eq!(
            format!("ctx {context} marshal=00000000 unmarshal hr={hr:08x} p={} call={call:08x} ran={}", relation(&w, p, object, 0), who(w.ran_on(object))),
            World::windows(&format!("ctx {context} "))
        );
    }
}

#[test]
fn an_interface_without_a_marshaller_is_not_marshalled() {
    let mut w = World::new(8);
    w.apartment(OWNER, true);
    let object = w.object();
    for (label, which, context, flags) in [("custom-local", "custom", 0, 0), ("custom-tablestrong", "custom", 3, 1), ("auto-unregistered", "auto", 3, 0)] {
        let stream = w.stream();
        let hr = w.api("CoMarshalInterface", &[stream, iid(which), object, context, 0, flags]);
        assert_eq!(format!("ctx {label} marshal hr={hr:08x} refs={}", w.refs(object)), World::windows(&format!("ctx {label} ")));
        assert!(w.streams[&stream].data.is_empty());
    }
}

#[test]
fn a_32_bit_proxy_takes_its_methods_arguments_off_the_stack() {
    let mut w = World::new(4);
    let (object, hr, p) = handed_over(&mut w, true, false, "persist", 3);
    assert_eq!((hr, relation(&w, p, object, 0)), (0, "other"));
    // QueryInterface 3 slots, AddRef and Release 1, GetClassID 2;
    // IDispatch's Invoke 9.
    assert_eq!(w.outcome(&format!("{PREFIX}1"), &[p]).arg_count, 1);
    let call = w.through(OWNER, &format!("{PREFIX}3"), &[p, OUT2]);
    assert_eq!((call.wide, call.arg_count, who(w.ran_on(object))), (Some(0), 2, "owner"));
    let qi = w.through(OWNER, &format!("{PREFIX}0"), &[p, iid("dispatch"), OUT]);
    assert_eq!((qi.wide, qi.arg_count), (Some(0), 3));
    let dispatch = w.get(OUT);
    assert_ne!(dispatch, w.face(object, DISPATCH));
    let invoke = w.through(OWNER, &format!("{PREFIX}6"), &[dispatch, 7, 0x100, 0, 1, 0, 0, 0, 0]);
    assert_eq!(invoke.arg_count, 9);
    let qi = w.through(OWNER, &format!("{PREFIX}0"), &[p, iid("custom"), OUT]);
    assert_eq!(qi.wide, Some(0x8000_4002), "no marshaller");
    let _ = (AUTO, PERSIST);
}

#[test]
fn a_proxy_marshalled_again_is_the_object_in_its_own_apartment() {
    let mut w = World::new(8);
    let (object, _, p) = handed_over(&mut w, true, false, "persist", 3);
    // Thread 2 marshals the proxy; thread 1 (the object's apartment) has
    // it: the object itself; thread 3, another apartment: a proxy.
    let stream = w.stream();
    assert_eq!(w.api("CoMarshalInterface", &[stream, iid("persist"), p, 3, 0, 1]), 0);
    w.thread = OWNER;
    w.rewind(stream);
    w.api("CoUnmarshalInterface", &[stream, iid("persist"), OUT]);
    assert_eq!(w.get(OUT), w.face(object, PERSIST));
    w.thread = 3;
    w.apartment(3, true);
    w.rewind(stream);
    w.api("CoUnmarshalInterface", &[stream, iid("persist"), OUT]);
    let again = w.get(OUT);
    assert_eq!(get(&w.ctx, again).map(|proxy| (proxy.real, proxy.owner)), Some((w.face(object, PERSIST), OWNER)));
}
