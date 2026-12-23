//! The global interface table against what Windows answered (`com1622.c`,
//! run 51330462244: the `git` lines of `testdata/com1622-windows.txt`).
//! Thread 1 (an STA) registers the probe's object; thread 2, another STA,
//! has it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::apartment_world::{iid, World, OUT, PERSIST};

const COOKIE: u64 = 0x880;

fn relation(_w: &World, p: u64, object: u64) -> &'static str {
    match p {
        0xAAAA => "untouched",
        0 => "null",
        p if p >= object && p < object + 0x40 => "obj",
        _ => "other",
    }
}

fn cookie(w: &mut World) -> &'static str {
    match w.memory.read_u32(COOKIE as u32).unwrap() {
        0xAAAA => "untouched",
        0 => "zero",
        _ => "set",
    }
}

#[test]
fn the_global_interface_table_hands_an_object_to_another_apartment() {
    let mut w = World::new(8);
    w.apartment(1, true);
    w.apartment(2, true);
    let ctx = w.ctx.clone();
    assert_eq!(create(&ctx, &mut w, iid("unknown"), OUT), S_OK);
    let table = w.get(OUT);
    let object = w.object();
    w.memory.write_u32(COOKIE as u32, 0xAAAA).unwrap();
    let hr = w.api("Git_RegisterInterfaceInGlobal", &[table, object, iid("persist"), COOKIE]);
    assert_eq!(format!("git register hr={hr:08x} cookie={} refs={}", cookie(&mut w), w.refs(object)), World::windows("git register "));
    let registered = u64::from(w.memory.read_u32(COOKIE as u32).unwrap());
    // In its own apartment: the object.
    w.put(OUT, 0xAAAA);
    let hr = w.api("Git_GetInterfaceFromGlobal", &[table, registered, iid("persist"), OUT]);
    let p = w.get(OUT);
    assert_eq!(format!("git same-apartment get hr={hr:08x} p={} refs={}", relation(&w, p, object), w.refs(object)), World::windows("git same-apartment get"));
    w.objects.get_mut(&object).unwrap().refs -= 1;
    // Any IID is kept, one with no marshaller or one the object lacks.
    for (label, which) in [("register-custom", "custom"), ("register-lacking", "stream")] {
        w.memory.write_u32(COOKIE as u32, 0xAAAA).unwrap();
        let hr = w.api("Git_RegisterInterfaceInGlobal", &[table, object, iid(which), COOKIE]);
        let line = format!("git {label} hr={hr:08x} cookie={}", cookie(&mut w));
        assert!(World::windows(&format!("git {label} ")).starts_with(&line), "{line}");
    }
    // The same table in every apartment.
    w.thread = 2;
    assert_eq!(create(&ctx, &mut w, iid("unknown"), OUT), S_OK);
    assert_eq!(format!("git other same-object={}", u8::from(w.get(OUT) == table)), World::windows("git other same-object"));
    // In another: a proxy, its call on the registering thread.
    w.put(OUT, 0xAAAA);
    let hr = w.api("Git_GetInterfaceFromGlobal", &[table, registered, iid("persist"), OUT]);
    let p = w.get(OUT);
    let call = w.through(1, "OleProxy_3", &[p, 0x900]).wide.unwrap();
    assert_eq!(
        format!("git other get hr={hr:08x} p={} call={call:08x} ran={}", relation(&w, p, object), if w.ran_on(object) == 1 { "owner" } else { "caller" }),
        World::windows("git other get ").split(' ').filter(|word| !word.starts_with("refs=")).collect::<Vec<_>>().join(" ")
    );
    assert_eq!(crate::win32::nt6::proxy::get(&w.ctx, p).map(|proxy| proxy.real), Some(w.face(object, PERSIST)));
    w.through(1, "OleProxy_2", &[p]);
    for (label, which, cookie) in [("get-dispatch", "dispatch", registered), ("get-custom", "custom", registered), ("get-badcookie", "persist", 0x12345)] {
        w.put(OUT, 0xAAAA);
        let hr = w.api("Git_GetInterfaceFromGlobal", &[table, cookie, iid(which), OUT]);
        let got = w.get(OUT);
        assert_eq!(format!("git other {label} hr={hr:08x} p={}", relation(&w, got, object)), World::windows(&format!("git other {label} ")));
        if hr == S_OK {
            w.through(1, "OleProxy_2", &[got]);
        }
    }
    let before = w.refs(object);
    let hr = w.api("Git_RevokeInterfaceFromGlobal", &[table, registered]);
    assert_eq!((hr, w.refs(object)), (S_OK, before - 1), "the object let go");
    w.put(OUT, 0xAAAA);
    let hr = w.api("Git_GetInterfaceFromGlobal", &[table, registered, iid("persist"), OUT]);
    let got = w.get(OUT);
    assert_eq!(format!("git other get-revoked hr={hr:08x} p={}", relation(&w, got, object)), World::windows("git other get-revoked"));
    assert_eq!(format!("git other revoke-again hr={:08x}", w.api("Git_RevokeInterfaceFromGlobal", &[table, registered])), World::windows("git other revoke-again"));
}
