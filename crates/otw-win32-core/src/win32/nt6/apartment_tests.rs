//! Calls into the multithreaded apartment against what Windows answered
//! (`com1622.c` round `mta`, run 51359008635, Server 2025 64-bit; its
//! 32-bit run and Server 2022's the same): the `mta` lines of
//! `testdata/com1622-windows.txt`, replayed with the probe's objects
//! (`apartment_world`), 32- and 64-bit. Thread 11 is the object's
//! apartment, 12 the caller's, 13 another thread of the MTA.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::apartment_world::{iid, World, OUT, OUT2};

const OWNER: u32 = 11;
const CALLER: u32 = 12;
const JOINED: u32 = 13;
const SECOND: u32 = 14;
/// Where the probe's callee writes what it asks.
const SEEN: u64 = 0x880;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Joins {
    Sta,
    Mta,
    Nothing,
}

fn join(w: &mut World, thread: u32, joins: Joins) {
    match joins {
        Joins::Sta => w.apartment(thread, true),
        Joins::Mta => w.apartment(thread, false),
        Joins::Nothing => {}
    }
}

fn who(thread: u64) -> &'static str {
    match thread {
        0xAAAA => "untouched",
        t if t == u64::from(JOINED) => "joined",
        0 => "none",
        t if t == u64::from(OWNER) => "owner",
        t if t == u64::from(CALLER) => "caller",
        _ => "other",
    }
}

fn apt_name(kind: u64) -> &'static str {
    match kind {
        0 => "sta",
        1 => "mta",
        2 => "na",
        3 => "mainsta",
        _ => "none",
    }
}

fn relation(p: u64, object: u64) -> &'static str {
    match p {
        0xAAAA => "untouched",
        0 => "null",
        p if p >= object && p < object + 0x40 => "obj",
        _ => "other",
    }
}

/// The words of Windows' line `prefix` but those whose key is not in
/// `keep`.
fn windows(prefix: &str, keep: &[&str]) -> String {
    World::windows(prefix).split(' ').filter(|word| !word.contains('=') || keep.iter().any(|k| word.starts_with(&format!("{k}=")))).collect::<Vec<_>>().join(" ")
}

/// CoGetContextToken on `thread` (0: it failed).
fn token_of(w: &mut World, thread: u32) -> u64 {
    let running = std::mem::replace(&mut w.thread, thread);
    w.put(SEEN, 0);
    let token = if w.api("CoGetContextToken", &[SEEN]) == 0 { w.get(SEEN) } else { 0 };
    w.thread = running;
    token
}

/// The probe's object's GetClassID: what its thread sees (`see()`).
fn see(w: &mut World, _kind: u64, _slot: u64, _args: &[u64]) -> Option<u64> {
    let thread = w.thread;
    let (kind, qualifier) = apartment_type(&w.ctx, thread).map_or((u64::MAX, 0), |(k, q)| (u64::from(k), u64::from(q)));
    w.put(SEEN, 0xAAAA);
    let caller_hr = w.api("CoGetCallerTID", &[SEEN]);
    let caller = u64::from(w.memory.read_u32(SEEN as u32).unwrap());
    let number = w.api("CoGetCurrentProcess", &[]);
    let token = token_of(w, thread);
    for (key, value) in [("tid", u64::from(thread)), ("apt", kind), ("q", qualifier), ("chr", caller_hr), ("ctid", caller), ("proc", number), ("token", token)] {
        w.seen.insert(key, value);
    }
    None
}

/// GetClassID of `p`: the object itself called on this thread, a proxy
/// through its apartment.
fn class_id(w: &mut World, p: u64, object: u64) -> u64 {
    if p == object {
        crate::win32::nt6::typeinfo::call_method(w, p, 3, &[OUT2]).unwrap()
    } else {
        w.through(OWNER, &format!("{}3", super::super::proxy::PREFIX), &[p, OUT2]).wide.unwrap()
    }
}

/// An object of `OWNER`'s apartment marshalled there (normal, in the
/// process) on a stream of its own.
fn marshalled(w: &mut World) -> (u64, u64) {
    let running = std::mem::replace(&mut w.thread, OWNER);
    let object = w.object();
    let stream = w.stream();
    assert_eq!(w.api("CoMarshalInterface", &[stream, iid("persist"), object, 3, 0, 0]), 0);
    w.rewind(stream);
    w.thread = running;
    (object, stream)
}

fn unmarshal(w: &mut World, thread: u32, stream: u64) -> (u64, u64) {
    let running = std::mem::replace(&mut w.thread, thread);
    w.put(OUT, 0xAAAA);
    let hr = w.api("CoUnmarshalInterface", &[stream, iid("persist"), OUT]);
    let p = w.get(OUT);
    w.thread = running;
    (hr, p)
}

#[test]
fn a_call_from_an_sta_into_the_mta_runs_on_a_thread_of_the_mta() {
    // Windows: from an STA, on a thread that is neither the caller, the
    // object's, nor one that joined the MTA, the same for the next call;
    // the callee in the MTA (no qualifier), in its context, CoGetCallerTID
    // the caller, CoGetCurrentProcess another thread's. From the MTA or
    // the implicit MTA: the object itself, called on the caller's thread.
    // An STA object: on its thread, CoGetCallerTID the caller only when it
    // is an STA's.
    let cases = [
        ("mta-sta", false, Joins::Sta),
        ("mta-mta", false, Joins::Mta),
        ("mta-implicit", false, Joins::Nothing),
        ("sta-sta", true, Joins::Sta),
        ("sta-mta", true, Joins::Mta),
        ("sta-implicit", true, Joins::Nothing),
    ];
    for ptr_size in [4, 8] {
        for (label, owner_sta, caller) in cases {
            let mut w = World::new(ptr_size);
            w.with_mta_workers();
            w.apartment(JOINED, false);
            w.apartment(OWNER, owner_sta);
            join(&mut w, CALLER, caller);
            let (object, stream) = marshalled(&mut w);
            let (mine, owners, mta) = (token_of(&mut w, CALLER), token_of(&mut w, OWNER), token_of(&mut w, JOINED));
            let token_name = |token: u64| match token {
                0 => "none",
                t if t == mine => "caller",
                t if t == owners => "owner",
                t if t == mta => "mta",
                _ => "other",
            };
            w.thread = CALLER;
            let (kind, qualifier) = apartment_type(&w.ctx, CALLER).unwrap();
            let number = w.api("CoGetCurrentProcess", &[]);
            let (hr, p) = unmarshal(&mut w, CALLER, stream);
            assert_eq!(
                format!("mta {label} unmarshal hr={hr:08x} p={} caller apt={} q={qualifier}", relation(p, object), apt_name(u64::from(kind))),
                World::windows(&format!("mta {label} unmarshal")),
                "{ptr_size} {label}"
            );
            w.hook = Some(see);
            let hr = class_id(&mut w, p, object);
            let s = w.seen.clone();
            let again = class_id(&mut w, p, object);
            assert_eq!(
                format!(
                    "mta {label} call hr={hr:08x} ran={} apt={} q={} callertid hr={:08x} tid={} proc={} token={} again hr={again:08x} same-thread={}",
                    who(s["tid"]),
                    apt_name(s["apt"]),
                    s["q"],
                    s["chr"],
                    who(s["ctid"]),
                    if s["proc"] == number { "same" } else { "other" },
                    token_name(s["token"]),
                    u8::from(w.seen["tid"] == s["tid"])
                ),
                World::windows(&format!("mta {label} call")),
                "{ptr_size} {label}"
            );
            // (One thread of the MTA made for an STA's calls into it.)
            let made = if label == "mta-sta" { 1 } else { 0 };
            assert_eq!(w.created.len(), made, "{ptr_size} {label}");
        }
    }
}

/// The probe's slow method: the second call comes while the first is
/// under way (the MTA's other thread takes it then).
fn overlapping(w: &mut World, _kind: u64, _slot: u64, _args: &[u64]) -> Option<u64> {
    let n = w.seen.get("calls").copied().unwrap_or(0);
    w.seen.insert("calls", n + 1);
    w.seen.insert(if n == 0 { "first" } else { "second" }, u64::from(w.thread));
    let inside = w.seen.get("inside").copied().unwrap_or(0) + 1;
    w.seen.insert("inside", inside);
    let most = w.seen.get("most").copied().unwrap_or(0).max(inside);
    w.seen.insert("most", most);
    if n == 0 {
        let me = w.thread;
        if let Some(other) = workers(&w.ctx).into_iter().find(|&t| t != me) {
            w.thread = other;
            w.api(MTA_WORKER, &[0]);
            w.thread = me;
        }
    }
    w.seen.insert("inside", inside - 1);
    None
}

#[test]
fn two_sta_callers_at_once_are_carried_out_by_two_threads_of_the_mta() {
    // Windows: two STAs calling an MTA object at once: both calls under way
    // together, on two threads, neither the object's.
    for ptr_size in [4, 8] {
        let mut w = World::new(ptr_size);
        w.with_mta_workers();
        w.apartment(OWNER, false);
        w.apartment(CALLER, true);
        w.apartment(SECOND, true);
        let (object, first) = marshalled(&mut w);
        w.thread = OWNER;
        let second = w.stream();
        assert_eq!(w.api("CoMarshalInterface", &[second, iid("persist"), object, 3, 0, 0]), 0);
        w.rewind(second);
        let (_, p) = unmarshal(&mut w, CALLER, first);
        let (_, q) = unmarshal(&mut w, SECOND, second);
        w.hook = Some(overlapping);
        let name = format!("{}3", super::super::proxy::PREFIX);
        w.thread = CALLER;
        assert_eq!(w.outcome(&name, &[p, OUT2]).wide, Some(0), "waits");
        w.thread = SECOND;
        assert_eq!(w.outcome(&name, &[q, OUT2]).wide, Some(0), "waits");
        assert_eq!(w.created.len(), 2, "a thread of the MTA for each");
        w.thread = w.created[0];
        w.api(MTA_WORKER, &[0]);
        w.thread = CALLER;
        assert_eq!(w.outcome(&name, &[p, OUT2]).wide, Some(0));
        w.thread = SECOND;
        assert_eq!(w.outcome(&name, &[q, OUT2]).wide, Some(0));
        assert!(!incoming(&w.ctx, MTA));
        let s = &w.seen;
        assert_eq!(
            format!(
                "mta concurrent calls={} most={} distinct={} owner={}",
                s["calls"],
                s["most"],
                u8::from(s["first"] != s["second"]),
                u8::from(s["first"] == u64::from(OWNER) || s["second"] == u64::from(OWNER))
            ),
            World::windows("mta concurrent")
        );
    }
}

#[test]
fn an_sta_waiting_for_the_mta_carries_out_a_call_back_into_it() {
    // Windows (`mta pump sta callback`): the MTA object calls back an
    // object of the waiting STA caller's: the call runs on the caller's
    // thread, in its STA.
    for ptr_size in [4, 8] {
        let mut w = World::new(ptr_size);
        w.with_mta_workers();
        w.apartment(OWNER, false);
        w.apartment(CALLER, true);
        let (object, stream) = marshalled(&mut w);
        let (_, p) = unmarshal(&mut w, CALLER, stream);
        let name = format!("{}3", super::super::proxy::PREFIX);
        w.thread = CALLER;
        let mine = w.object();
        let back_stream = w.stream();
        assert_eq!(w.api("CoMarshalInterface", &[back_stream, iid("persist"), mine, 3, 0, 0]), 0);
        w.rewind(back_stream);
        assert_eq!(w.outcome(&name, &[p, OUT2]).wide, Some(0), "waits for the MTA");
        // The MTA's thread (the callee) calls the caller's object back.
        let worker = w.created[0];
        let (hr, back) = unmarshal(&mut w, worker, back_stream);
        w.thread = worker;
        assert_eq!(w.outcome(&name, &[back, OUT2]).wide, Some(0), "waits for the STA");
        // The caller, still waiting, carries it out.
        w.thread = CALLER;
        assert_eq!(w.outcome(&name, &[p, OUT2]).wide, Some(0));
        let ran = if w.ran_on(mine) == CALLER { "caller" } else { "other" };
        let kind = apartment_type(&w.ctx, w.ran_on(mine)).map_or(u64::MAX, |(k, _)| u64::from(k));
        w.pump_mta();
        w.thread = CALLER;
        let outer = w.outcome(&name, &[p, OUT2]).wide.unwrap();
        assert_eq!(who(u64::from(w.ran_on(object))), "other");
        assert_eq!(
            format!("mta pump sta callback hr={outer:08x} unmarshal={hr:08x} ran={ran} apt={}", apt_name(kind)),
            windows("mta pump sta callback", &["hr", "unmarshal", "ran", "apt"])
        );
    }
}

#[test]
fn a_call_into_the_mta_once_no_thread_is_in_it_is_disconnected() {
    // Windows: data of an MTA that ended still unmarshals (a proxy); its
    // calls and QueryInterface fail with RPC_E_DISCONNECTED, Release
    // answers 0; a thread in no apartment is in the implicit MTA while the
    // MTA is there, in none after.
    for ptr_size in [4, 8] {
        let mut w = World::new(ptr_size);
        w.with_mta_workers();
        w.apartment(OWNER, false);
        w.apartment(CALLER, true);
        let (object, stream) = marshalled(&mut w);
        crate::win32::sync::new_thread_handle(&w.ctx, OWNER);
        crate::win32::sync::thread_exited(&w.ctx, OWNER, 0);
        let (hr, p) = unmarshal(&mut w, CALLER, stream);
        w.thread = CALLER;
        let call = class_id(&mut w, p, object);
        let release = w.api(&format!("{}2", super::super::proxy::PREFIX), &[p]);
        assert_eq!(
            format!("mta dead gone-before unmarshal hr={hr:08x} p={} call hr={call:08x} release={release}", relation(p, object)),
            World::windows("mta dead gone-before unmarshal"),
            "{ptr_size}"
        );

        let mut w = World::new(ptr_size);
        w.with_mta_workers();
        w.apartment(OWNER, false);
        w.apartment(CALLER, true);
        let (object, stream) = marshalled(&mut w);
        let (hr, p) = unmarshal(&mut w, CALLER, stream);
        w.thread = CALLER;
        let alive = class_id(&mut w, p, object);
        let ran = who(u64::from(w.ran_on(object)));
        let implicit = |w: &mut World, label: &str| {
            let (kind, qualifier, hr) = apartment_type(&w.ctx, 99).map_or((-1, 0, 0x8004_01F0u64), |(k, q)| (k as i32, q, 0));
            let token = w.ctx.clone();
            let running = std::mem::replace(&mut w.thread, 99);
            w.put(SEEN, 0);
            let token_hr = crate::win32::nt6::call(&token, w, "CoGetContextToken", &[SEEN]).unwrap().wide.unwrap();
            w.thread = running;
            format!("mta {label} apt hr={hr:08x} t={kind} q={qualifier} token hr={token_hr:08x}")
        };
        assert_eq!(implicit(&mut w, "implicit-alive"), World::windows("mta implicit-alive"));
        crate::win32::sync::new_thread_handle(&w.ctx, OWNER);
        crate::win32::sync::thread_exited(&w.ctx, OWNER, 0);
        assert_eq!(implicit(&mut w, "implicit-gone"), World::windows("mta implicit-gone"));
        w.thread = CALLER;
        let call = class_id(&mut w, p, object);
        let qi = w.api(&format!("{}0", super::super::proxy::PREFIX), &[p, iid("dispatch"), OUT]);
        let release = w.api(&format!("{}2", super::super::proxy::PREFIX), &[p]);
        assert_eq!(
            format!("mta dead gone-after unmarshal hr={hr:08x} p={} alive-call hr={alive:08x} ran={ran} call hr={call:08x} qi hr={qi:08x} release={release}", relation(p, object)),
            windows("mta dead gone-after unmarshal", &["hr", "p", "ran", "release"]),
            "{ptr_size}"
        );
    }
}

#[test]
fn the_mtas_threads_end_once_it_is_gone() {
    // (OTW's own: a thread of the MTA that finds no thread of the program
    // in it any more ends.)
    let mut w = World::new(8);
    w.with_mta_workers();
    w.apartment(OWNER, false);
    w.apartment(CALLER, true);
    let (object, stream) = marshalled(&mut w);
    let (_, p) = unmarshal(&mut w, CALLER, stream);
    w.thread = CALLER;
    class_id(&mut w, p, object);
    assert_eq!(workers(&w.ctx).len(), 1);
    crate::win32::sync::new_thread_handle(&w.ctx, OWNER);
    crate::win32::sync::thread_exited(&w.ctx, OWNER, 0);
    w.pump_mta();
    assert!(workers(&w.ctx).is_empty());
}
