//! The proxy manager's interfaces and the blanket functions against what
//! Windows answered (`com1622.c`, run 51344663274, Server 2025 64-bit;
//! Server 2022's and the 32-bit runs the same but for IMarshal's size):
//! the `sec` lines of `testdata/com1622-windows.txt`, replayed with the
//! probe's objects (`apartment_world`). Thread 1 is the object's
//! apartment, thread 2 the caller's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::apartment_world::{iid, World, PERSIST};
use crate::win32::nt6::proxy;
use crate::win32::GuestMemory;

const OWNER: u32 = 1;
const CALLER: u32 = 2;
/// The blanket's out values, a copy's, the manager's interfaces, a
/// MULTI_QI list.
const OUTS: u64 = 0x3000;
const OUT: u64 = 0x3100;
const OUT2: u64 = 0x3110;
const LIST: u64 = 0x3200;

fn untouched(w: &mut World, at: u64) {
    for i in 0..7 {
        w.put(OUTS + 8 * i, 0xAAAA);
    }
    let _ = at;
}

/// The probe's text of a blanket written at OUTS (`what=hr:...`).
fn blanket(w: &mut World, what: &str, hr: u64) -> String {
    let word = |w: &mut World, i: u64| w.memory.read_u32((OUTS + 8 * i) as u32).unwrap();
    let pointer = |w: &mut World, i: u64| match w.get(OUTS + 8 * i) {
        0xAAAA => "untouched",
        0 => "null",
        _ => "set",
    };
    format!(
        " {what}={hr:08x}:{:x}:{:x}:{}:{:x}:{:x}:{}:{:x}",
        word(w, 0),
        word(w, 1),
        pointer(w, 2),
        word(w, 3),
        word(w, 4),
        pointer(w, 5),
        word(w, 6)
    )
}

fn outs() -> [u64; 7] {
    [OUTS, OUTS + 8, OUTS + 16, OUTS + 24, OUTS + 32, OUTS + 40, OUTS + 48]
}

/// CoQueryProxyBlanket of `p`, as the probe prints it.
fn query(w: &mut World, what: &str, p: u64) -> String {
    untouched(w, OUTS);
    let mut args = vec![p];
    args.extend(outs());
    let hr = w.api("CoQueryProxyBlanket", &args);
    blanket(w, what, hr)
}

fn set(w: &mut World, p: u64, authn: u64, level: u64, imp: u64) -> u64 {
    w.api("CoSetProxyBlanket", &[p, authn, 0, 0, level, imp, 0, 0])
}

fn rel(w: &World, p: u64, object: u64, me: u64) -> &'static str {
    match p {
        0xAAAA => "untouched",
        0 => "null",
        p if p == me => "self",
        p if w.objects.contains_key(&object) && p >= object && p < object + 0x40 => "obj",
        _ => "other",
    }
}

/// A method of a proxy or of one of the manager's interfaces, called by
/// the running thread (the object's apartment carrying it out).
fn method(w: &mut World, this: u64, slot: usize, args: &[u64]) -> u64 {
    let mut all = vec![this];
    all.extend_from_slice(args);
    let name = format!("OleProxy_{slot}");
    let mut outcome = w.outcome(&name, &all);
    // (Made again each time it waited for the object's apartment.)
    while crate::win32::nt6::apartment::incoming(&w.ctx, OWNER) {
        w.pump(OWNER);
        outcome = w.outcome(&name, &all);
    }
    outcome.wide.unwrap()
}

fn qi(w: &mut World, this: u64, name: &str) -> u64 {
    w.put(OUT, 0);
    method(w, this, 0, &[iid(name), OUT]);
    w.get(OUT)
}

fn handed_over(w: &mut World, owner_sta: bool) -> (u64, u64) {
    w.apartment(OWNER, owner_sta);
    w.apartment(CALLER, true);
    w.thread = OWNER;
    let object = w.object();
    let stream = w.stream();
    assert_eq!(w.api("CoMarshalInterface", &[stream, iid("persist"), object, 3, 0, 0]), 0);
    w.rewind(stream);
    w.thread = CALLER;
    assert_eq!(w.api("CoUnmarshalInterface", &[stream, iid("persist"), OUT]), 0);
    (object, w.get(OUT))
}

#[test]
fn a_proxys_blanket_is_the_processs_but_for_the_impersonation_level_asked() {
    for (label, owner_sta) in [("sta-sta", true), ("mta-sta", false)] {
        let mut w = World::new(8);
        let (object, p) = handed_over(&mut w, owner_sta);
        let line = format!("sec {label} query{}", query(&mut w, "p", p));
        assert_eq!(line, World::windows(&format!("sec {label} query")));
        // WINNT, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE.
        let hr = set(&mut w, p, 10, 3, 3);
        let line = format!("sec {label} set-winnt hr={hr:08x}{}", query(&mut w, "then", p));
        assert_eq!(line, World::windows(&format!("sec {label} set-winnt")));
        // The defaults (COLE_DEFAULT_PRINCIPAL, COLE_DEFAULT_AUTHINFO).
        let hr = w.api("CoSetProxyBlanket", &[p, u64::from(u32::MAX), u64::from(u32::MAX), u64::MAX, 0, 0, u64::MAX, 0x800]);
        let line = format!("sec {label} set-default hr={hr:08x}{}", query(&mut w, "then", p));
        assert_eq!(line, World::windows(&format!("sec {label} set-default")));
        // No authentication, RPC_C_IMP_LEVEL_IDENTIFY; the call as before.
        let hr = set(&mut w, p, 0, 1, 2);
        let then = query(&mut w, "then", p);
        let call = method(&mut w, p, 3, &[OUT2]);
        let ran = if w.ran_on(object) == OWNER { "owner" } else { "caller" };
        let line = format!("sec {label} set-none hr={hr:08x}{then} call={call:08x} ran={ran}");
        if owner_sta {
            assert_eq!(line, World::windows(&format!("sec {label} set-none")));
        } else {
            // (#1669: an MTA object runs on the caller's thread in OTW.)
            assert!(World::windows(&format!("sec {label} set-none")).starts_with(line.split(" call=").next().unwrap()));
        }
        let line = format!("sec {label} set-badauthn hr={:08x} badlevel={:08x} badimp={:08x}", set(&mut w, p, 0x1234, 3, 3), set(&mut w, p, 10, 9, 3), set(&mut w, p, 10, 3, 9));
        assert_eq!(line, World::windows(&format!("sec {label} set-badauthn")));
    }
}

#[test]
fn an_object_that_is_no_proxy_or_null_has_no_blanket() {
    let mut w = World::new(8);
    let (_, p) = handed_over(&mut w, true);
    let mine = w.object();
    let set_hr = set(&mut w, mine, 10, 3, 3);
    let queried = query(&mut w, "query", mine);
    w.put(OUT, 0xAAAA);
    let copy = w.api("CoCopyProxy", &[mine, OUT]);
    let out = w.memory.read_ptr(OUT as u32).unwrap();
    let line = format!("sec sta-sta object set={set_hr:08x}{queried} copy={copy:08x}:{} refs={}", rel(&w, out, mine, 0), w.refs(mine));
    assert_eq!(line, World::windows("sec sta-sta object").split(" asked=").next().unwrap());
    let set_hr = set(&mut w, 0, 10, 3, 3);
    let queried = query(&mut w, "query", 0);
    w.put(OUT, 0xAAAA);
    let copy = w.api("CoCopyProxy", &[0, OUT]);
    let out = w.memory.read_ptr(OUT as u32).unwrap();
    let untouched = rel(&w, out, mine, 0);
    let null_out = w.api("CoCopyProxy", &[p, 0]);
    assert_eq!(
        format!("sec sta-sta null set={set_hr:08x}{queried} copy={copy:08x}:{untouched} copy-null-out={null_out:08x}"),
        World::windows("sec sta-sta null")
    );
}

#[test]
fn co_copy_proxy_makes_another_proxy_of_the_object_with_its_own_blanket() {
    let mut w = World::new(8);
    let (object, p) = handed_over(&mut w, true);
    w.put(OUT2, 0);
    let hr = w.api("CoCopyProxy", &[p, OUT2]);
    let copy = w.get(OUT2);
    set(&mut w, p, 10, 3, 3);
    let blankets = format!("{}{}", query(&mut w, "p", p), query(&mut w, "copy", copy));
    let u1 = qi(&mut w, p, "unknown");
    let u2 = qi(&mut w, copy, "unknown");
    let q = qi(&mut w, copy, "persist");
    let call = method(&mut w, copy, 3, &[OUT2 + 8]);
    let ran = if w.ran_on(object) == OWNER { "owner" } else { "caller" };
    let line = format!(
        "sec sta-sta copy hr={hr:08x} p={}{blankets} same-identity={} qi-persist={} is-p={} call={call:08x} ran={ran}",
        rel(&w, copy, object, p),
        u8::from(u1 == u2),
        rel(&w, q, object, copy),
        u8::from(q == p)
    );
    // (The copy's AddRef and Release answer the manager's count on
    // Windows, the copy's own here.)
    assert_eq!(line, World::windows("sec sta-sta copy").split(" addref=").next().unwrap());
    for interface in [u1, u2, q] {
        method(&mut w, interface, 2, &[]);
    }
    assert_eq!(method(&mut w, copy, 2, &[]), 0);
    assert!(proxy::get(&w.ctx, p).is_some(), "the proxy copied stays");
}

#[test]
fn iclientsecurity_is_the_managers_and_answers_for_its_proxies() {
    let mut w = World::new(8);
    let (object, p) = handed_over(&mut w, true);
    set(&mut w, p, 10, 3, 3);
    let mine = w.object();
    let cs = qi(&mut w, p, "clientsecurity");
    let cs2 = qi(&mut w, p, "clientsecurity");
    let u1 = qi(&mut w, p, "unknown");
    let u2 = qi(&mut w, cs, "unknown");
    let q = qi(&mut w, cs, "persist");
    let mut line = format!("sec sta-sta cs hr=00000000 twice={} identity={} qi-persist={}", u8::from(cs == cs2), u8::from(u1 == u2), rel(&w, q, object, p));
    let blanket_of = |w: &mut World, what: &str, of: u64| {
        untouched(w, OUTS);
        let mut args = vec![of];
        args.extend(outs());
        let hr = method(w, cs, 3, &args);
        blanket(w, what, hr)
    };
    line += &blanket_of(&mut w, "query", p);
    // RPC_C_AUTHN_LEVEL_PKT_PRIVACY, RPC_C_IMP_LEVEL_DELEGATE.
    let hr = method(&mut w, cs, 4, &[p, 10, 0, 0, 6, 4, 0, 0]);
    line += &format!(" set={hr:08x}");
    line += &blanket_of(&mut w, "then", p);
    let face = w.face(mine, PERSIST);
    line += &blanket_of(&mut w, "object", face);
    line += &blanket_of(&mut w, "self", cs);
    let hr = method(&mut w, cs, 4, &[mine, 10, 0, 0, 3, 3, 0, 0]);
    line += &format!(" set-object={hr:08x}");
    w.put(OUT2, 0xAAAA);
    let hr = method(&mut w, cs, 5, &[p, OUT2]);
    let copy = w.get(OUT2);
    line += &format!(" copy={hr:08x}:{}", rel(&w, copy, object, p));
    w.put(OUT2, 0xAAAA);
    let hr = method(&mut w, cs, 5, &[mine, OUT2]);
    let out = w.memory.read_ptr(OUT2 as u32).unwrap();
    line += &format!(" copy-object={hr:08x}:{}", rel(&w, out, mine, 0));
    let windows = World::windows("sec sta-sta cs ");
    let windows: Vec<&str> = windows.split(' ').filter(|word| !word.starts_with("addref=") && !word.starts_with("release=")).collect();
    assert_eq!(line, windows.join(" "));
    for interface in [cs, cs2, u1, u2, q, copy] {
        method(&mut w, interface, 2, &[]);
    }
}

#[test]
fn imultiqi_asks_for_the_entries_it_has_not() {
    let mut w = World::new(8);
    let (object, p) = handed_over(&mut w, true);
    let mq = qi(&mut w, p, "multiqi");
    // MULTI_QI {pIID, pItf, hr}: 24 bytes for a 64-bit program.
    let fill = |w: &mut World, names: &[&str], itf: u64| {
        for (index, name) in names.iter().enumerate() {
            let at = LIST + 24 * index as u64;
            w.put(at, iid(name));
            w.put(at + 8, itf);
            w.memory.write_u32((at + 16) as u32, if itf == 0 { 0xAAAA } else { 0 }).unwrap();
        }
    };
    let entries = |w: &mut World, n: usize| -> String {
        (0..n)
            .map(|index| {
                let at = LIST + 24 * index as u64;
                let hr = w.memory.read_u32((at + 16) as u32).unwrap();
                let itf = w.get(at + 8);
                format!(" {index}={hr:08x}:{}", rel(w, itf, object, p))
            })
            .collect()
    };
    let four = ["dispatch", "custom", "persist", "stream"];
    fill(&mut w, &four, 0xAAAA);
    let hr = method(&mut w, mq, 3, &[4, LIST]);
    let mut line = format!("sec sta-sta multiqi hr=00000000 query={hr:08x}{}", entries(&mut w, 4));
    fill(&mut w, &four, 0);
    let hr = method(&mut w, mq, 3, &[4, LIST]);
    line += &format!(" null={hr:08x}{}", entries(&mut w, 4));
    fill(&mut w, &["dispatch", "persist"], 0);
    let hr = method(&mut w, mq, 3, &[2, LIST]);
    let (a, b) = (w.memory.read_u32((LIST + 16) as u32).unwrap(), w.memory.read_u32((LIST + 40) as u32).unwrap());
    line += &format!(" all={hr:08x}:{a:08x}:{b:08x}");
    fill(&mut w, &["custom"], 0);
    let hr = method(&mut w, mq, 3, &[1, LIST]);
    line += &format!(" none={hr:08x}:{:08x}", w.memory.read_u32((LIST + 16) as u32).unwrap());
    line += &format!(" zero={:08x}", method(&mut w, mq, 3, &[0, LIST]));
    assert_eq!(line, World::windows("sec sta-sta multiqi"));
}

#[test]
fn irpcoptions_icallfactory_imarshal_and_iproxymanager_answer_as_on_windows() {
    let mut w = World::new(8);
    let (object, p) = handed_over(&mut w, true);
    let mine = w.object();
    let ro = qi(&mut w, p, "rpcoptions");
    let read = |w: &mut World| w.get(OUT2);
    w.put(OUT2, 0xAAAA);
    let timeout = method(&mut w, ro, 4, &[p, 1, OUT2]);
    let mut line = format!("sec sta-sta rpcoptions hr=00000000 timeout={timeout:08x}:{:x}", read(&mut w));
    w.put(OUT2, 0xAAAA);
    let locality = method(&mut w, ro, 4, &[p, 2, OUT2]);
    line += &format!(" locality={locality:08x}:{:x}", read(&mut w));
    let set = method(&mut w, ro, 3, &[p, 1, 5]);
    w.put(OUT2, 0xAAAA);
    let again = method(&mut w, ro, 4, &[p, 1, OUT2]);
    line += &format!(" set-timeout={set:08x}:{again:08x}:{:x}", read(&mut w));
    line += &format!(" set-locality={:08x}", method(&mut w, ro, 3, &[p, 2, 1]));
    w.put(OUT2, 0xAAAA);
    let other = method(&mut w, ro, 4, &[p, 7, OUT2]);
    line += &format!(" other={other:08x}:{:x}", read(&mut w));
    w.put(OUT2, 0xAAAA);
    let face = w.face(mine, PERSIST);
    let of_object = method(&mut w, ro, 4, &[face, 1, OUT2]);
    line += &format!(" object={of_object:08x}:{:x}", read(&mut w));
    assert_eq!(line, World::windows("sec sta-sta rpcoptions"));
    let cf = qi(&mut w, p, "callfactory");
    w.put(OUT2, 0xAAAA);
    let create = method(&mut w, cf, 3, &[iid("persist"), 0, iid("unknown"), OUT2]);
    let out = w.memory.read_ptr(OUT2 as u32).unwrap();
    assert_eq!(format!("sec sta-sta callfactory hr=00000000 create={create:08x}:{}", rel(&w, out, object, p)), World::windows("sec sta-sta callfactory"));
    let m = qi(&mut w, p, "marshal");
    let class = method(&mut w, m, 3, &[iid("persist"), p, 3, 0, 0, 0x3300]);
    let clsid: String = w.memory.read_bytes(0x3300, 16).unwrap().iter().map(|b| format!("{b:02x}")).collect();
    let size = method(&mut w, m, 4, &[iid("persist"), p, 3, 0, 0, 0x3310]);
    let bytes = w.memory.read_u32(0x3310).unwrap();
    let line = format!("sec sta-sta marshal hr=00000000 class={class:08x}:{clsid} size={size:08x}:{bytes}");
    assert!(World::windows("sec sta-sta marshal").starts_with(&line), "{line}");
    let pm = qi(&mut w, p, "proxymanager");
    let u1 = qi(&mut w, p, "unknown");
    let u2 = qi(&mut w, pm, "unknown");
    assert_eq!(
        format!("sec sta-sta proxymanager hr=00000000 p={} identity={} is-unknown={}", rel(&w, pm, object, p), u8::from(u1 == u2), u8::from(pm == u1)),
        World::windows("sec sta-sta proxymanager")
    );
    for interface in [ro, cf, m, pm, u1, u2] {
        method(&mut w, interface, 2, &[]);
    }
    // The object's references back once the proxy is let go.
    let left = method(&mut w, p, 2, &[]);
    assert_eq!(format!("sec sta-sta release left={left} refs={}", w.refs(object)), World::windows("sec sta-sta release"));
}

#[test]
fn a_32_bit_programs_manager_methods_take_their_arguments_off_the_stack() {
    let mut w = World::new(4);
    let (_, p) = handed_over(&mut w, true);
    let cs = qi(&mut w, p, "clientsecurity");
    let outcome = w.outcome("OleProxy_3", &[cs, p, OUTS, OUTS + 4, OUTS + 8, OUTS + 12, OUTS + 16, OUTS + 20, OUTS + 24]);
    assert_eq!((outcome.wide, outcome.arg_count), (Some(0), 9));
    assert_eq!(w.memory.read_u32(OUTS as u32 + 16).unwrap(), 2, "RPC_C_IMP_LEVEL_IDENTIFY");
    assert_eq!(w.outcome("OleProxy_5", &[cs, p, OUT]).arg_count, 3);
}
