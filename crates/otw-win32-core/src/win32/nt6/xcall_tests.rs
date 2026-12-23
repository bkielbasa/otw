//! COM calls between two processes of the test (#1673), each an
//! `apartment_world::World` with a process ID of its own, against what
//! Windows does (com1622.c round `xp`, the `xp` lines of
//! `testdata/com1622-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::apartment_world::{iid, World, DISPATCH, OUT, OUT2, PERSIST};

const MSHCTX_LOCAL: u64 = 0;
const MSHLFLAGS_TABLESTRONG: u64 = 1;

/// A process of the test: its own ID, its thread 1 a single-threaded
/// apartment with a channel window.
fn process() -> (World, u32) {
    let mut w = World::new(8);
    let pid = kobj::with(|k| k.new_pid(0, false));
    w.ctx.shared.borrow_mut().pid = pid;
    w.with_channel_window();
    w.apartment(1, true);
    (w, pid)
}

/// The server's object's methods: GetTypeInfoCount says 3105 (and what
/// CoGetCallerTID answers there); Invoke looks at its argument and answers
/// VT_I4 3105 (DISPID 1) or the object's IDispatch (DISPID 2).
fn server(w: &mut World, kind: u64, slot: u64, args: &[u64]) -> Option<u64> {
    match (kind, slot) {
        (DISPATCH, 3) => {
            w.see();
            w.memory.write_u32(args[1] as u32, 3105).unwrap();
            Some(0)
        }
        (DISPATCH, 6) if args[1] == 2 => {
            let object = args[0] - 0x10;
            w.objects.get_mut(&object).unwrap().refs += 1;
            w.memory.write_bytes(args[6] as u32, &[9, 0]).unwrap();
            w.put(args[6] + 8, args[0]);
            Some(0)
        }
        (DISPATCH, 6) => {
            let rgvarg = w.get(args[5]);
            let vt = u64::from(u16::from_le_bytes(w.memory.read_bytes(rgvarg as u32, 2).unwrap().try_into().unwrap()));
            let unknown = w.get(rgvarg + 8);
            let riid = w.memory.read_bytes(args[2] as u32, 16).unwrap();
            w.seen.insert("vt", vt);
            w.seen.insert("proxy", u64::from(proxy::get(&w.ctx, unknown).is_some_and(|p| p.remote.is_some())));
            w.seen.insert("excep", args[7]);
            w.seen.insert("riid", u64::from(riid == [0; 16]));
            w.memory.write_bytes(args[6] as u32, &[3, 0]).unwrap();
            w.memory.write_u32((args[6] + 8) as u32, 3105).unwrap();
            w.memory.write_u32(args[8] as u32, 7).unwrap();
            Some(0)
        }
        _ => None,
    }
}

/// `a`'s object marshalled (IDispatch, `flags`) and the data had in `b`'s
/// stream.
fn hand_over(a: &mut World, b: &mut World, object: u64, flags: u64) -> u64 {
    let stream = a.stream();
    assert_eq!(a.api("CoMarshalInterface", &[stream, iid("dispatch"), a.face(object, DISPATCH), MSHCTX_LOCAL, 0, flags]), 0);
    let theirs = b.stream();
    b.streams.get_mut(&theirs).unwrap().data = a.streams[&stream].data.clone();
    theirs
}

/// A call `b` makes that waits for `a`'s thread 1: made, carried out there
/// (its channel window's WM_USER), made again.
fn across(b: &mut World, a: &mut World, name: &str, args: &[u64]) -> u64 {
    b.outcome(name, args);
    a.pump(1);
    b.api(name, args)
}

#[test]
fn a_call_from_another_process_runs_on_the_objects_thread_there() {
    let line = World::windows("xp call ");
    assert!(line.contains("ran=owner pid=child apt=mainsta caller-hr=00000001 caller=caller"), "{line}");
    let (mut a, pa) = process();
    let (mut b, _) = process();
    a.hook = Some(server);
    let object = a.object();
    let stream = hand_over(&mut a, &mut b, object, 0);
    let held = a.refs(object);
    assert_eq!(b.api("CoUnmarshalInterface", &[stream, iid("dispatch"), OUT]), 0);
    let p = b.get(OUT);
    // A proxy of the other process's object; the unmarshal changed nothing
    // there (`xp unmarshal`).
    assert_eq!(proxy::get(&b.ctx, p).and_then(|p| p.remote), Some(Remote { pid: pa }));
    assert_eq!(a.refs(object), held);
    // The call waits for the object's thread, told by WM_USER posted to
    // its channel window.
    b.put(OUT2, 0);
    let first = b.outcome("OleProxy_3", &[p, OUT2]);
    assert_eq!(first.wide, Some(0));
    assert_eq!(waiting(&a.ctx, 1), 1);
    let hwnd = apartment::window_of(&a.ctx, 1).unwrap();
    assert!(kobj::with(|k| k.inbox.get(&pa).is_some_and(|q| q.iter().any(|m| m.hwnd == hwnd && m.message == WM_USER && m.kind == crate::win32::xmsg::Kind::Posted))));
    a.pump(1);
    assert_eq!(b.api("OleProxy_3", &[p, OUT2]), 0);
    assert_eq!(b.memory.read_u32(OUT2 as u32).unwrap(), 3105);
    // On the object's thread; CoGetCallerTID there: S_FALSE, the caller's
    // thread.
    assert_eq!(a.ran_on(object), 1);
    assert_eq!((a.seen["tid"], a.seen["chr"], a.seen["ctid"]), (1, 1, 1));
    assert_eq!(waiting(&a.ctx, 1), 0);
}

#[test]
fn a_proxy_counts_its_own_references_and_lets_the_objects_go_with_its_last() {
    assert!(World::windows("xp refs ").contains("addref=2,3 child-refs=4 release=2,1 child-refs=4"));
    let (mut a, _) = process();
    let (mut b, _) = process();
    let object = a.object();
    let before = a.refs(object);
    let stream = hand_over(&mut a, &mut b, object, 0);
    assert_eq!(b.api("CoUnmarshalInterface", &[stream, iid("dispatch"), OUT]), 0);
    let p = b.get(OUT);
    let held = a.refs(object);
    // AddRef and Release stay in the proxy.
    assert_eq!((b.api("OleProxy_1", &[p]), b.api("OleProxy_2", &[p])), (2, 1));
    assert_eq!(a.refs(object), held);
    // QueryInterface asks the object there once: its own entry.
    assert_eq!(across(&mut b, &mut a, "OleProxy_0", &[p, iid("persist"), OUT2]), 0);
    let persist = b.get(OUT2);
    assert_eq!(a.refs(object), held + 1);
    assert_eq!(b.api("OleProxy_2", &[persist]), 0);
    // Let go, it is kept while the object has a proxy: found again with
    // no call.
    assert_eq!(b.api("OleProxy_0", &[p, iid("persist"), OUT2]), 0);
    assert_eq!((b.get(OUT2), waiting(&a.ctx, 1)), (persist, 0));
    assert_eq!(b.api("OleProxy_2", &[persist]), 0);
    // The last proxy let go: both entries go there.
    assert_eq!(b.api("OleProxy_2", &[p]), 0);
    assert!(proxy::get(&b.ctx, p).is_none() && proxy::get(&b.ctx, persist).is_none());
    assert_eq!(waiting(&a.ctx, 1), 1);
    a.pump(1);
    assert_eq!(a.refs(object), before);
}

#[test]
fn interfaces_bstrs_and_variants_cross_both_ways() {
    let (mut a, pa) = process();
    let (mut b, pb) = process();
    a.hook = Some(server);
    let object = a.object();
    let stream = hand_over(&mut a, &mut b, object, 0);
    assert_eq!(b.api("CoUnmarshalInterface", &[stream, iid("dispatch"), OUT]), 0);
    let p = b.get(OUT);
    // Invoke with an interface of the caller's in its DISPPARAMS (and a
    // REFIID, no EXCEPINFO): the callee has it as a proxy of the caller's
    // object, let go after the call there.
    let mine = b.object();
    let mine_before = b.refs(mine);
    const PARAMS: u64 = 0xA00;
    const ARGS: u64 = 0xA40;
    const RESULT: u64 = 0xA80;
    const RIID: u64 = 0xAC0;
    b.memory.write_bytes(ARGS as u32, &[13, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    b.put(ARGS + 8, b.face(mine, PERSIST));
    b.put(PARAMS, ARGS);
    b.put(PARAMS + 8, 0);
    b.memory.write_bytes((PARAMS + 16) as u32, &[1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    b.memory.write_bytes(RIID as u32, &[0; 16]).unwrap();
    b.memory.write_bytes(RESULT as u32, &[0; 24]).unwrap();
    let invoke = [p, 1, RIID, 0, 1, PARAMS, RESULT, 0x7777, OUT2];
    b.outcome("OleProxy_6", &invoke);
    assert_eq!(b.refs(mine), mine_before + 1);
    a.pump(1);
    assert_eq!((a.seen["vt"], a.seen["proxy"], a.seen["excep"], a.seen["riid"]), (13, 1, 0, 1));
    assert_eq!(b.api("OleProxy_6", &invoke), 0);
    assert_eq!(b.memory.read_bytes(RESULT as u32, 2).unwrap(), [3, 0]);
    assert_eq!((b.memory.read_u32((RESULT + 8) as u32).unwrap(), b.memory.read_u32(OUT2 as u32).unwrap()), (3105, 7));
    // Its Release comes to the caller's apartment.
    assert_eq!(waiting(&b.ctx, 1), 1);
    b.pump(1);
    assert_eq!(b.refs(mine), mine_before);
    // The object's own IDispatch out in a VARIANT: the caller's proxy of
    // it again (its new entry there let go).
    let held = a.refs(object);
    let invoke = [p, 2, RIID, 0, 1, PARAMS, RESULT, 0, OUT2];
    b.memory.write_bytes((PARAMS + 16) as u32, &[0; 8]).unwrap();
    b.put(PARAMS, 0);
    assert_eq!(across(&mut b, &mut a, "OleProxy_6", &invoke), 0);
    assert_eq!(b.memory.read_bytes(RESULT as u32, 2).unwrap(), [9, 0]);
    assert_eq!(b.get(RESULT + 8), p);
    assert_eq!(proxy::get(&b.ctx, p).map(|p| (p.remote, p.identity)), Some((Some(Remote { pid: pa }), object)));
    assert_eq!(a.refs(object), held + 1);
    a.pump(1);
    assert_eq!(a.refs(object), held);
    // (A reference more: two Releases let it go, and its entry there.)
    assert_eq!((b.api("OleProxy_2", &[p]), b.api("OleProxy_2", &[p])), (1, 0));
    a.pump(1);
    assert_eq!(a.refs(object), held - 1);
    let _ = pb;
}

#[test]
fn a_method_whose_arguments_are_not_described_is_not_carried() {
    let (mut a, _) = process();
    let (mut b, _) = process();
    let object = a.object();
    let stream = hand_over(&mut a, &mut b, object, 0);
    assert_eq!(b.api("CoUnmarshalInterface", &[stream, iid("dispatch"), OUT]), 0);
    let p = b.get(OUT);
    // GetIDsOfNames' names.
    assert_eq!(b.api("OleProxy_5", &[p, 0, 0x900, 1, 0, OUT2]), E_NOTIMPL);
    assert_eq!(waiting(&a.ctx, 1), 0);
}

#[test]
fn a_disconnected_object_fails_its_calls_and_queries() {
    let line = World::windows("xp disconnect ");
    assert!(line.contains("call hr=80010108") && line.contains("qi=80010114"), "{line}");
    let (mut a, _) = process();
    let (mut b, _) = process();
    let object = a.object();
    let before = a.refs(object);
    let stream = hand_over(&mut a, &mut b, object, 0);
    assert_eq!(b.api("CoUnmarshalInterface", &[stream, iid("dispatch"), OUT]), 0);
    let p = b.get(OUT);
    // Its references let go at once.
    let ctx = a.ctx.clone();
    let face = a.face(object, PERSIST);
    assert_eq!(marshal::disconnect_object(&ctx, &mut a, face), 0);
    assert_eq!(a.refs(object), before);
    assert_eq!(across(&mut b, &mut a, "OleProxy_3", &[p, OUT2]), RPC_E_DISCONNECTED);
    assert_eq!(across(&mut b, &mut a, "OleProxy_0", &[p, iid("persist"), OUT2]), RPC_E_INVALID_OBJECT);
    assert_eq!(b.api("OleProxy_2", &[p]), 0);
}

#[test]
fn a_dead_servers_calls_and_data_fail_as_unavailable() {
    let line = World::windows("xp death ");
    assert!(line.contains("call hr=800706ba") && line.contains("unmarshal-after=800706ba"), "{line}");
    let (mut a, pa) = process();
    let (mut b, _) = process();
    let object = a.object();
    let stream = hand_over(&mut a, &mut b, object, 0);
    let later = hand_over(&mut a, &mut b, object, 0);
    assert_eq!(b.api("CoUnmarshalInterface", &[stream, iid("dispatch"), OUT]), 0);
    let p = b.get(OUT);
    assert_eq!(across(&mut b, &mut a, "OleProxy_0", &[p, iid("persist"), OUT2]), 0);
    let persist = b.get(OUT2);
    assert_eq!(b.api("OleProxy_2", &[persist]), 0);
    // A call waiting when the process ends, and one after.
    b.outcome("OleProxy_3", &[p, OUT2]);
    kobj::end(pa, 1);
    assert_eq!(b.api("OleProxy_3", &[p, OUT2]), RPC_S_SERVER_UNAVAILABLE);
    assert_eq!(b.api("OleProxy_3", &[p, OUT2]), RPC_S_SERVER_UNAVAILABLE);
    // The interface QueryInterface found before: still had.
    assert_eq!(b.api("OleProxy_0", &[p, iid("persist"), OUT2]), 0);
    assert_eq!(b.api("CoUnmarshalInterface", &[later, iid("dispatch"), OUT]), RPC_S_SERVER_UNAVAILABLE);
    assert_eq!(b.get(OUT), 0);
}

#[test]
fn table_data_unmarshals_to_the_same_proxy_each_time() {
    assert!(World::windows("xp table ").contains("first=00000000 second=00000000"));
    let (mut a, _) = process();
    let (mut b, _) = process();
    let object = a.object();
    let before = a.refs(object);
    let stream = hand_over(&mut a, &mut b, object, MSHLFLAGS_TABLESTRONG);
    let unmarshal = |a: &mut World, b: &mut World| {
        b.rewind(stream);
        across(b, a, "CoUnmarshalInterface", &[stream, iid("dispatch"), OUT]);
        b.get(OUT)
    };
    let first = unmarshal(&mut a, &mut b);
    assert_ne!(first, 0);
    let second = unmarshal(&mut a, &mut b);
    assert_eq!(second, first);
    assert_eq!(b.api("OleProxy_2", &[first]), 1);
    assert_eq!(b.api("OleProxy_2", &[first]), 0);
    b.rewind(stream);
    assert_eq!(b.api("CoReleaseMarshalData", &[stream]), 0);
    // The proxy's entry and the table's let go there.
    a.pump(1);
    assert_eq!(a.refs(object), before);
}

#[test]
fn the_multithreaded_apartments_object_is_called_on_a_thread_of_its_own() {
    let (mut a, _) = process();
    let (mut b, _) = process();
    a.apartment(1, false);
    a.with_mta_workers();
    a.hook = Some(server);
    let object = a.object();
    let stream = hand_over(&mut a, &mut b, object, 0);
    assert_eq!(b.api("CoUnmarshalInterface", &[stream, iid("dispatch"), OUT]), 0);
    let p = b.get(OUT);
    b.outcome("OleProxy_3", &[p, OUT2]);
    assert_eq!(waiting(&a.ctx, MTA), 1);
    // A look of the process's (a thread of it about to call, or waking):
    // a thread of the MTA made for it, which carries it out.
    let ctx = a.ctx.clone();
    look(&ctx, &mut a);
    assert_eq!(a.created.len(), 1);
    a.pump_mta();
    assert_eq!(b.api("OleProxy_3", &[p, OUT2]), 0);
    assert_eq!(b.memory.read_u32(OUT2 as u32).unwrap(), 3105);
    assert_eq!(a.ran_on(object), a.created[0]);
}
