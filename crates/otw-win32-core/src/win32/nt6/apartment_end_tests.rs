//! IContextCallback::ContextCallback across apartments and what
//! CoUninitialize does to an apartment, against what Windows answered
//! (`com1622.c` round `cbk` and the `dead` lines, run 51359008635, Server
//! 2025 64-bit; its 32-bit run and Server 2022's the same): replayed with
//! the probe's objects (`apartment_world`), 32- and 64-bit, the threads
//! joining their apartments with OLE32's CoInitializeEx and leaving them
//! with CoUninitialize.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{apt_name, class_id, marshalled, relation, token_of, unmarshal, who, windows, Joins, CALLER, JOINED, OWNER};
use super::*;
use crate::win32::nt6::apartment_world::{iid, World, CALLBACK_ADDRESS, OUT, OUT2};

/// The ComCallData the callback is given.
const PARAM: u64 = 0x8C0;
/// IIDs the probe gives ContextCallback and QueryInterface.
const IID_CONTEXT_CALLBACK: u64 = 0x600;
const IID_THREADING_INFO: u64 = 0x610;
const IID_ENUM_VARIANT: u64 = 0x620;
const IID_NO_REENTRANCY: u64 = 0x630;
const OTHER: u32 = 20;

const fn ole(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}

fn world(ptr_size: u32) -> World {
    let mut w = World::new(ptr_size);
    w.with_mta_workers();
    w.callback = Some(callback);
    // {0A299774-3E4E-FC42-1D9D-72CEE105CA57}
    let no_reentrancy = [0x74, 0x97, 0x29, 0x0A, 0x4E, 0x3E, 0x42, 0xFC, 0x1D, 0x9D, 0x72, 0xCE, 0xE1, 0x05, 0xCA, 0x57];
    for (at, guid) in [(IID_CONTEXT_CALLBACK, ole(0x1DA)), (IID_THREADING_INFO, ole(0x1CE)), (IID_ENUM_VARIANT, ole(0x2_0404)), (IID_NO_REENTRANCY, no_reentrancy)] {
        w.memory.write_bytes(at as u32, &guid).unwrap();
    }
    w
}

/// OLE32's CoInitializeEx on `thread` (an STA's or the MTA's).
fn co_init(w: &mut World, thread: u32, sta: bool) -> u32 {
    let running = std::mem::replace(&mut w.thread, thread);
    let ctx = w.ctx.clone();
    let hr = crate::win32::nt6::win32(&ctx, w, "OLE32.dll", "CoInitializeEx", &[0, if sta { 2 } else { 0 }]);
    w.thread = running;
    hr
}

fn co_uninit(w: &mut World, thread: u32) {
    let running = std::mem::replace(&mut w.thread, thread);
    let ctx = w.ctx.clone();
    crate::win32::nt6::win32(&ctx, w, "OLE32.dll", "CoUninitialize", &[]);
    w.thread = running;
}

fn enter(w: &mut World, thread: u32, joins: Joins) {
    match joins {
        Joins::Sta => assert_eq!(co_init(w, thread, true), 0),
        Joins::Mta => assert_eq!(co_init(w, thread, false), 0),
        Joins::Nothing => {}
    }
}

fn end_thread(w: &mut World, thread: u32) {
    crate::win32::sync::new_thread_handle(&w.ctx, thread);
    crate::win32::sync::thread_exited(&w.ctx, thread, 0);
}

/// The probe's callback: what its thread sees, and its data.
fn callback(w: &mut World, args: &[u64]) -> u64 {
    w.see();
    w.seen.insert("param", args[0]);
    w.seen.get("ret").copied().unwrap_or(0)
}

/// The IContextCallback of `thread`'s context.
fn context_of(w: &mut World, thread: u32) -> u64 {
    let running = std::mem::replace(&mut w.thread, thread);
    assert_eq!(w.api("CoGetObjectContext", &[IID_CONTEXT_CALLBACK, OUT]), 0);
    let cb = w.get(OUT);
    w.thread = running;
    cb
}

/// The tokens the probe names: the caller's, the owner's, the MTA's.
struct Tokens {
    mine: u64,
    owner: u64,
    mta: u64,
    number: u64,
}

impl Tokens {
    fn of(w: &mut World) -> Self {
        let running = std::mem::replace(&mut w.thread, CALLER);
        let number = w.api("CoGetCurrentProcess", &[]);
        w.thread = running;
        Tokens { mine: token_of(w, CALLER), owner: token_of(w, OWNER), mta: token_of(w, JOINED), number }
    }

    fn name(&self, token: u64) -> &'static str {
        match token {
            0 => "none",
            t if t == self.mine => "caller",
            t if t == self.owner => "owner",
            t if t == self.mta => "mta",
            _ => "other",
        }
    }
}

/// ContextCallback(cb, the probe's callback, its data, riid, method)
/// called by the running thread, the context's apartment carrying it out
/// if it waits: its HRESULT, and whether it waited.
fn context_call(w: &mut World, cb: u64, riid: u64, method: u64, ret: u64) -> (u64, bool) {
    w.seen.clear();
    w.seen.insert("ret", ret);
    let args = [cb, u64::from(CALLBACK_ADDRESS), PARAM, riid, method, 0];
    let first = w.outcome("CtxCallback_ContextCallback", &args).wide.unwrap();
    if incoming(&w.ctx, MTA) {
        w.pump_mta();
    } else if incoming(&w.ctx, OWNER) {
        w.pump(OWNER);
    } else {
        return (first, false);
    }
    (w.outcome("CtxCallback_ContextCallback", &args).wide.unwrap(), true)
}

/// The probe's `cbk` line of a ContextCallback, `took=` left out.
fn line(w: &World, label: &str, name: &str, method: u64, ret: u64, hr: u64, tokens: &Tokens) -> String {
    let s = |key: &str| w.seen.get(key).copied().unwrap_or(0);
    let same = s("param") == PARAM;
    format!(
        "cbk {label} {name}/{method} ret={ret:08x} hr={hr:08x} ran={} apt={} q={} callertid hr={:08x} tid={} proc={} token={} param={} fields={}",
        who(s("tid")),
        apt_name(s("apt")),
        s("q"),
        s("chr"),
        who(s("ctid")),
        if s("proc") == tokens.number { "same" } else { "other" },
        tokens.name(s("token")),
        if same { "same" } else { "none" },
        u8::from(same)
    )
}

fn expected(label: &str, name: &str, method: u64, ret: u64) -> String {
    World::windows(&format!("cbk {label} {name}/{method} ret={ret:08x} ")).split(' ').filter(|word| !word.starts_with("took=")).collect::<Vec<_>>().join(" ")
}

/// The probe's `cbk ... info` line: the context's IComThreadingInfo
/// called by the running thread, and its IUnknown against the owner's
/// token.
fn info(w: &mut World, label: &str, cb: u64, owner_token: u64) -> String {
    w.put(OUT, 0);
    let qi = w.api("CtxCallback_QueryInterface", &[cb, IID_THREADING_INFO, OUT]);
    let threading = w.get(OUT);
    w.put(OUT2, u64::from(u32::MAX));
    let apt_hr = w.api("CtxThreading_GetCurrentApartmentType", &[threading, OUT2]);
    let apt = w.memory.read_u32(OUT2 as u32).unwrap() as i32;
    w.put(OUT2, u64::from(u32::MAX));
    let thread_hr = w.api("CtxThreading_GetCurrentThreadType", &[threading, OUT2]);
    let thread = w.memory.read_u32(OUT2 as u32).unwrap() as i32;
    w.api("CtxThreading_Release", &[threading]);
    let unknown_hr = w.api("CtxCallback_QueryInterface", &[cb, iid("unknown"), OUT]);
    let unknown = w.get(OUT);
    w.api("ObjCtx_Release", &[unknown]);
    format!(
        "cbk {label} info qi={qi:08x} apt hr={apt_hr:08x} t={apt} thread hr={thread_hr:08x} t={thread} unknown hr={unknown_hr:08x} is-token={}",
        u8::from(unknown == owner_token)
    )
}

#[test]
fn context_callback_runs_in_the_contexts_apartment() {
    // Windows: into an STA's context from the MTA, another STA or a thread
    // in the implicit MTA, on the STA's thread; into the MTA's from an STA
    // on a thread of the MTA, from the MTA on the caller's; its data the
    // pointer given, any IID and method taken, the callback's HRESULT the
    // call's. IComThreadingInfo answers for the calling thread.
    let enum_variant = |method, ret| ("enumvariant", IID_ENUM_VARIANT, method, ret);
    let full = [
        enum_variant(3, 0),
        enum_variant(3, 0x0004_1622),
        enum_variant(3, 0x8004_1622),
        ("noreentrancy", IID_NO_REENTRANCY, 5, 0),
        ("unknown", iid("unknown"), 0, 0),
        ("unknown", iid("unknown"), 2, 0),
        ("unknown", iid("unknown"), 5, 0),
        ("dispatch", iid("dispatch"), 6, 0),
        ("custom", iid("custom"), 3, 0),
    ];
    let cases = [
        ("mta-sta", true, Joins::Mta, true, true),
        ("sta-sta", true, Joins::Sta, false, true),
        ("none-sta", true, Joins::Nothing, false, false),
        ("sta-mta", false, Joins::Sta, false, true),
        ("mta-mta", false, Joins::Mta, false, false),
        ("implicit-mta", false, Joins::Nothing, false, false),
    ];
    for ptr_size in [4, 8] {
        for (label, owner_sta, caller, all, with_info) in cases {
            let mut w = world(ptr_size);
            enter(&mut w, JOINED, Joins::Mta);
            enter(&mut w, OWNER, if owner_sta { Joins::Sta } else { Joins::Mta });
            enter(&mut w, CALLER, caller);
            let cb = context_of(&mut w, OWNER);
            let tokens = Tokens::of(&mut w);
            w.thread = CALLER;
            let calls = if all { &full[..] } else { &full[..1] };
            for &(name, riid, method, ret) in calls {
                let (hr, _) = context_call(&mut w, cb, riid, method, ret);
                assert_eq!(line(&w, label, name, method, ret, hr, &tokens), expected(label, name, method, ret), "{ptr_size} {label}");
            }
            if with_info {
                w.thread = CALLER;
                assert_eq!(info(&mut w, label, cb, tokens.owner), World::windows(&format!("cbk {label} info")), "{ptr_size} {label}");
            }
        }
    }
}

#[test]
fn context_callback_waits_for_an_sta_that_does_not_pump_and_fails_for_one_that_ended() {
    for ptr_size in [4, 8] {
        // `late`: the callback has not run until the STA looks for
        // messages; then on its thread.
        let mut w = world(ptr_size);
        enter(&mut w, JOINED, Joins::Mta);
        enter(&mut w, OWNER, Joins::Sta);
        enter(&mut w, CALLER, Joins::Mta);
        let cb = context_of(&mut w, OWNER);
        let tokens = Tokens::of(&mut w);
        w.thread = CALLER;
        w.seen.clear();
        let args = [cb, u64::from(CALLBACK_ADDRESS), PARAM, IID_ENUM_VARIANT, 3, 0];
        assert_eq!(w.outcome("CtxCallback_ContextCallback", &args).wide, Some(0), "waits");
        assert!(w.seen.is_empty(), "not run before the STA pumps");
        let (hr, waited) = context_call(&mut w, cb, IID_ENUM_VARIANT, 3, 0);
        assert!(waited && World::windows("cbk late ").ends_with("took=long"));
        assert_eq!(line(&w, "late", "enumvariant", 3, 0, hr, &tokens), expected("late", "enumvariant", 3, 0), "{ptr_size}");

        // `ended`: RPC_E_DISCONNECTED, not run; IComThreadingInfo still
        // answers (for the caller).
        let mut w = world(ptr_size);
        enter(&mut w, JOINED, Joins::Mta);
        enter(&mut w, OWNER, Joins::Sta);
        enter(&mut w, CALLER, Joins::Mta);
        let cb = context_of(&mut w, OWNER);
        let tokens = Tokens::of(&mut w);
        co_uninit(&mut w, OWNER);
        end_thread(&mut w, OWNER);
        w.thread = CALLER;
        let (hr, waited) = context_call(&mut w, cb, IID_ENUM_VARIANT, 3, 0);
        assert!(!waited);
        assert_eq!(line(&w, "ended", "enumvariant", 3, 0, hr, &tokens), expected("ended", "enumvariant", 3, 0), "{ptr_size}");
        assert_eq!(info(&mut w, "ended", cb, tokens.owner), World::windows("cbk ended info"), "{ptr_size}");
    }
}

#[test]
fn co_uninitialize_fails_the_calls_waiting_for_its_apartment() {
    // Windows: an STA that ends (CoUninitialize) without pumping: a
    // ContextCallback and a call through a proxy waiting for it fail with
    // RPC_E_DISCONNECTED, not run; the proxy's reference let go.
    for ptr_size in [4, 8] {
        let mut w = world(ptr_size);
        enter(&mut w, JOINED, Joins::Mta);
        enter(&mut w, OWNER, Joins::Sta);
        enter(&mut w, CALLER, Joins::Mta);
        let cb = context_of(&mut w, OWNER);
        let tokens = Tokens::of(&mut w);
        w.thread = CALLER;
        w.seen.clear();
        let args = [cb, u64::from(CALLBACK_ADDRESS), PARAM, IID_ENUM_VARIANT, 3, 0];
        assert_eq!(w.outcome("CtxCallback_ContextCallback", &args).wide, Some(0), "waits");
        co_uninit(&mut w, OWNER);
        w.thread = CALLER;
        let hr = w.outcome("CtxCallback_ContextCallback", &args).wide.unwrap();
        assert_eq!(line(&w, "uninit-callback", "enumvariant", 3, 0, hr, &tokens), expected("uninit-callback", "enumvariant", 3, 0), "{ptr_size}");

        let mut w = world(ptr_size);
        enter(&mut w, JOINED, Joins::Mta);
        enter(&mut w, OWNER, Joins::Sta);
        enter(&mut w, CALLER, Joins::Mta);
        let (object, stream) = marshalled(&mut w);
        let (hr, p) = unmarshal(&mut w, CALLER, stream);
        let name = format!("{}3", super::super::proxy::PREFIX);
        w.thread = CALLER;
        assert_eq!(w.outcome(&name, &[p, OUT2]).wide, Some(0), "waits");
        co_uninit(&mut w, OWNER);
        w.thread = CALLER;
        let call = w.outcome(&name, &[p, OUT2]).wide.unwrap();
        let ran = who(u64::from(w.ran_on(object)));
        let refs = w.refs(object);
        let release = w.api(&format!("{}2", super::super::proxy::PREFIX), &[p]);
        assert_eq!(
            format!("cbk uninit-call unmarshal hr={hr:08x} p={} call hr={call:08x} ran={ran} refs={refs} release={release}", relation(p, object)),
            windows("cbk uninit-call unmarshal", &["hr", "p", "ran", "refs", "release"]),
            "{ptr_size}"
        );
    }
}

#[test]
fn co_uninitialize_lets_go_of_what_the_apartments_objects_hold() {
    // Windows (`dead`, `mta dead`): when an STA, or the MTA's last thread,
    // leaves it, the references its marshalled data and the proxies of its
    // objects hold are let go; the data still unmarshals, to a proxy whose
    // calls fail (RPC_E_SERVER_DIED_DNE once the STA's thread is gone,
    // RPC_E_DISCONNECTED for the MTA), Release 0.
    for ptr_size in [4, 8] {
        for sta in [true, false] {
            let (prefix, caller) = if sta { ("dead", Joins::Mta) } else { ("mta dead", Joins::Sta) };
            let mut w = world(ptr_size);
            enter(&mut w, OWNER, if sta { Joins::Sta } else { Joins::Mta });
            enter(&mut w, CALLER, caller);
            let (object, stream) = marshalled(&mut w);
            co_uninit(&mut w, OWNER);
            end_thread(&mut w, OWNER);
            assert_eq!(format!("{prefix} gone-before refs={}", w.refs(object)), World::windows(&format!("{prefix} gone-before refs")), "{ptr_size}");
            let (hr, p) = unmarshal(&mut w, CALLER, stream);
            w.thread = CALLER;
            let call = class_id(&mut w, p, object);
            let release = w.api(&format!("{}2", super::super::proxy::PREFIX), &[p]);
            if sta {
                assert_eq!(format!("dead gone-before unmarshal hr={hr:08x} p={}", relation(p, object)), World::windows("dead gone-before unmarshal"));
                assert_eq!(format!("dead gone-before call hr={call:08x}"), World::windows("dead gone-before call"));
            } else {
                assert_eq!(
                    format!("mta dead gone-before unmarshal hr={hr:08x} p={} call hr={call:08x} release={release}", relation(p, object)),
                    World::windows("mta dead gone-before unmarshal")
                );
            }

            let mut w = world(ptr_size);
            enter(&mut w, OWNER, if sta { Joins::Sta } else { Joins::Mta });
            enter(&mut w, CALLER, caller);
            let (object, stream) = marshalled(&mut w);
            let (hr, p) = unmarshal(&mut w, CALLER, stream);
            w.thread = CALLER;
            let alive = class_id(&mut w, p, object);
            let ran = who(u64::from(w.ran_on(object)));
            co_uninit(&mut w, OWNER);
            end_thread(&mut w, OWNER);
            let refs = w.refs(object);
            w.thread = CALLER;
            let call = class_id(&mut w, p, object);
            let qi = w.api(&format!("{}0", super::super::proxy::PREFIX), &[p, iid("dispatch"), OUT]);
            let release = w.api(&format!("{}2", super::super::proxy::PREFIX), &[p]);
            let got = if sta {
                format!("dead gone-after unmarshal hr={hr:08x} p={} refs-at-end={refs} call hr={call:08x} qi hr={qi:08x} release={release}", relation(p, object))
            } else {
                format!("mta dead gone-after unmarshal hr={hr:08x} p={} alive-call hr={alive:08x} ran={ran} refs-at-end={refs} call hr={call:08x} qi hr={qi:08x} release={release}", relation(p, object))
            };
            assert_eq!(got, World::windows(&format!("{prefix} gone-after unmarshal")), "{ptr_size}");
        }
    }
}

#[test]
fn a_thread_that_left_its_apartment_is_in_none_or_the_implicit_mta() {
    // Windows: after CoInitializeEx(STA) and CoUninitialize, CO_E_NOTINITIALIZED
    // (no MTA) or the implicit MTA and its context (one there); it can join
    // the MTA then.
    for ptr_size in [4, 8] {
        for label in ["no-mta", "with-mta"] {
            let mut w = world(ptr_size);
            if label == "with-mta" {
                enter(&mut w, JOINED, Joins::Mta);
            }
            let mta = if label == "with-mta" { token_of(&mut w, JOINED) } else { 0 };
            assert_eq!(co_init(&mut w, OTHER, true), 0);
            co_uninit(&mut w, OTHER);
            let (kind, qualifier, hr) = apartment_type(&w.ctx, OTHER).map_or((-1, 0, 0x8004_01F0u64), |(k, q)| (k as i32, q, 0));
            w.thread = OTHER;
            w.put(OUT, 0);
            let token_hr = w.api("CoGetContextToken", &[OUT]);
            let token = if token_hr == 0 { w.get(OUT) } else { 0 };
            let reinit = co_init(&mut w, OTHER, false);
            assert_eq!(
                format!(
                    "cbk {label} after-uninit apt hr={hr:08x} t={kind} q={qualifier} token hr={token_hr:08x} token={} reinit-mta={reinit:08x}",
                    if token == 0 { "none" } else if token == mta { "mta" } else { "other" }
                ),
                World::windows(&format!("cbk {label} after-uninit")),
                "{ptr_size}"
            );
        }
    }
}

#[test]
fn co_uninitialize_revokes_the_apartments_global_interface_table_entries() {
    // Windows (`cbk git`): the entry an STA registered is revoked when it
    // ends, its reference let go: GetInterfaceFromGlobal and
    // RevokeInterfaceFromGlobal E_INVALIDARG.
    const COOKIE: u64 = 0x8E0;
    for ptr_size in [4, 8] {
        let mut w = world(ptr_size);
        enter(&mut w, OWNER, Joins::Sta);
        enter(&mut w, CALLER, Joins::Sta);
        w.thread = OWNER;
        let ctx = w.ctx.clone();
        assert_eq!(crate::win32::nt6::git::create(&ctx, &mut w, iid("unknown"), OUT), 0);
        let table = w.get(OUT);
        let object = w.object();
        let hr = w.api("Git_RegisterInterfaceInGlobal", &[table, object, iid("persist"), COOKIE]);
        let refs = w.refs(object);
        let cookie = u64::from(w.memory.read_u32(COOKIE as u32).unwrap());
        co_uninit(&mut w, OWNER);
        end_thread(&mut w, OWNER);
        let at_end = w.refs(object);
        w.thread = CALLER;
        w.put(OUT, 0xAAAA);
        let get = w.api("Git_GetInterfaceFromGlobal", &[table, cookie, iid("persist"), OUT]);
        let p = w.get(OUT);
        let revoke = w.api("Git_RevokeInterfaceFromGlobal", &[table, cookie]);
        assert_eq!(
            format!("cbk git register hr={hr:08x} refs={refs} refs-at-end={at_end} get hr={get:08x} p={} revoke hr={revoke:08x} refs={}", relation(p, object), w.refs(object)),
            World::windows("cbk git register"),
            "{ptr_size}"
        );
    }
}

#[test]
fn each_co_initialize_is_undone_by_one_co_uninitialize() {
    // (Each successful call, S_OK or S_FALSE, is balanced by a
    // CoUninitialize; the last one ends the apartment: `ini sta`, #1738.)
    let mut w = world(8);
    assert_eq!(co_init(&mut w, OWNER, true), 0);
    assert_eq!(co_init(&mut w, OWNER, true), 1, "S_FALSE");
    co_uninit(&mut w, OWNER);
    assert!(apartment_type(&w.ctx, OWNER).is_some());
    co_uninit(&mut w, OWNER);
    assert!(apartment_type(&w.ctx, OWNER).is_none());
    // One more does nothing.
    co_uninit(&mut w, OWNER);
    assert!(apartment_type(&w.ctx, OWNER).is_none());
}
