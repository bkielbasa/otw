//! Agile references, the Windows Runtime's error functions and
//! CoAllowSetForegroundWindow as Windows answered (nana2588.cpp `winrt`,
//! `agile`, `foreground` and `failfast`, run 52408905041), in 64-bit and
//! 32-bit processes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::apartment_world::{iid, World, OUT, PERSIST};

/// The world's object, which says it is agile.
fn agile(w: &mut World, kind: u64, slot: u64, args: &[u64]) -> Option<u64> {
    if kind != PERSIST || slot != 0 || git::guid_at(w, args[1]) != IID_AGILE_OBJECT {
        return None;
    }
    w.objects.get_mut(&args[0]).unwrap().refs += 1;
    w.put(args[2], args[0]);
    Some(S_OK)
}

#[test]
fn both_widths_have_them() {
    for (name, count) in [
        ("RoOriginateLanguageException", 3),
        ("RoTransformError", 3),
        ("RoFailFastWithErrorContext", 1),
        ("RoGetAgileReference", 4),
        ("CoAllowSetForegroundWindow", 2),
    ] {
        let import = ImportName::ByName(name.into());
        let dll = if name.starts_with("Co") { "OLE32.dll" } else { "api-ms-win-core-winrt-error-l1-1-1.dll" };
        assert_eq!(crate::win32::arg_count(dll, &import), Some(count), "{name}");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        assert_eq!(crate::win32::x64::arg_count(&ctx, dll, &import), Some(count), "{name}");
    }
}

#[test]
fn an_agile_objects_reference_gives_the_object_in_any_apartment() {
    for ptr_size in [8, 4] {
        let mut w = World::new(ptr_size);
        w.hook = Some(agile);
        let object = w.object();
        // (Before CoInitialize too.)
        for option in [0, 1] {
            assert_eq!(w.api("RoGetAgileReference", &[option, iid("persist"), object, OUT]), S_OK);
            let reference = w.get(OUT);
            assert_eq!(w.refs(object), 2, "held");
            w.apartment(2, true);
            w.thread = 2;
            assert_eq!(w.api("AgileRef_Resolve", &[reference, iid("persist"), OUT]), S_OK);
            assert_eq!(w.get(OUT), object);
            assert_eq!(w.api("AgileRef_Resolve", &[reference, iid("stream"), OUT]), E_NOINTERFACE);
            assert_eq!((w.get(OUT), w.refs(object)), (0, 3));
            w.objects.get_mut(&object).unwrap().refs -= 1;
            // Its own interfaces and count.
            assert_eq!(w.api("AgileRef_QueryInterface", &[reference, iid("agile"), OUT]), S_OK);
            assert_eq!(w.get(OUT), reference);
            assert_eq!(w.api("AgileRef_QueryInterface", &[reference, iid("persist"), OUT]), E_NOINTERFACE);
            assert_eq!(w.api("AgileRef_Release", &[reference]), 1);
            assert_eq!(w.api("AgileRef_Release", &[reference]), 0);
            assert_eq!(w.refs(object), 1, "let go");
        }
    }
}

#[test]
fn another_objects_reference_gives_a_proxy_in_another_apartment() {
    let mut w = World::new(8);
    w.apartment(1, true);
    w.apartment(2, true);
    let object = w.object();
    assert_eq!(w.api("RoGetAgileReference", &[0, iid("persist"), object, OUT]), S_OK);
    let reference = w.get(OUT);
    assert_eq!(w.api("AgileRef_Resolve", &[reference, iid("persist"), OUT]), S_OK);
    assert_eq!(w.get(OUT), object, "the object where it came from");
    w.objects.get_mut(&object).unwrap().refs -= 1;
    w.thread = 2;
    assert_eq!(w.api("AgileRef_Resolve", &[reference, iid("persist"), OUT]), S_OK);
    let proxy = w.get(OUT);
    assert_ne!(proxy, object);
    assert_eq!(crate::win32::nt6::proxy::get(&w.ctx, proxy).map(|proxy| proxy.real), Some(object));
    w.through(1, "OleProxy_2", &[proxy]);
    let before = w.refs(object);
    assert_eq!(w.api("AgileRef_Release", &[reference]), 0);
    assert_eq!(w.refs(object), before - 1, "let go");
}

#[test]
fn what_has_no_agile_reference() {
    for ptr_size in [8, 4] {
        let mut w = World::new(ptr_size);
        w.apartment(1, true);
        let object = w.object();
        for (option, interface, expected) in [(2, "persist", E_INVALIDARG), (0, "stream", E_NOINTERFACE)] {
            w.put(OUT, 0x77);
            assert_eq!(w.api("RoGetAgileReference", &[option, iid(interface), object, OUT]), expected);
            assert_eq!((w.get(OUT), w.refs(object)), (0, 1), "{interface}");
        }
    }
}

#[test]
fn errors_are_taken_when_they_are_ones() {
    let (e_fail, denied) = (0x8000_4005, 0x8007_0005);
    for ptr_size in [8, 4] {
        let mut w = World::new(ptr_size);
        for (error, taken) in [(e_fail, 1), (denied, 1), (0, 0)] {
            assert_eq!(w.api("RoOriginateLanguageException", &[error, 0, 0]), taken, "{error:x}");
        }
        for (before, after, taken) in [(e_fail, denied, 1), (e_fail, e_fail, 0), (e_fail, 0, 1), (0, e_fail, 1)] {
            assert_eq!(w.api("RoTransformError", &[before, after, 0]), taken, "{before:x} to {after:x}");
        }
        assert_eq!(w.outcome("RoFailFastWithErrorContext", &[denied]).exit_code, Some(0xC000_027B));
    }
}

/// An object with IForegroundTransfer, whose method answers S_OK.
fn transfers(w: &mut World, kind: u64, slot: u64, args: &[u64]) -> Option<u64> {
    if kind == PERSIST && slot == 0 && git::guid_at(w, args[1]) == IID_FOREGROUND_TRANSFER {
        w.objects.get_mut(&args[0]).unwrap().refs += 1;
        w.put(args[2], args[0]);
        return Some(S_OK);
    }
    (kind == PERSIST && slot == 3).then(|| {
        w.seen.insert("transfer", args[1]);
        S_OK
    })
}

#[test]
fn the_foreground_goes_through_the_objects_own_interface() {
    for ptr_size in [8, 4] {
        let mut w = World::new(ptr_size);
        let object = w.object();
        assert_eq!(w.api("CoAllowSetForegroundWindow", &[object, 0]), E_NOINTERFACE);
        assert_eq!(w.api("CoAllowSetForegroundWindow", &[0, 0]), E_INVALIDARG);
        assert_eq!(w.api("CoAllowSetForegroundWindow", &[object, 1]), E_INVALIDARG);
        w.hook = Some(transfers);
        assert_eq!(w.api("CoAllowSetForegroundWindow", &[object, 0]), S_OK);
        assert_eq!((w.seen.get("transfer"), w.refs(object)), (Some(&0), 1));
    }
}
