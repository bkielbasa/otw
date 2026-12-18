//! Bind contexts (`CreateBindCtx`): the `IBindCtx` that moniker binding
//! carries, holding the bind options, the objects bound so far (released
//! together) and named object parameters (URL monikers keep their binding
//! callbacks there).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{unicode, ApiContext, ApiOutcome, GuestMemory},
};

const S_OK: u32 = 0;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_FAIL: u32 = 0x8000_4005;
const E_INVALIDARG: u32 = 0x8007_0057;

/// IUnknown and IBindCtx {0000000E-0000-0000-C000-000000000046}.
const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IBINDCTX: [u8; 16] = [0x0E, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

pub const METHODS: &[&str] = &[
    "BindCtx_QueryInterface",
    "BindCtx_AddRef",
    "BindCtx_Release",
    "BindCtx_RegisterObjectBound",
    "BindCtx_RevokeObjectBound",
    "BindCtx_ReleaseBoundObjects",
    "BindCtx_SetBindOptions",
    "BindCtx_GetBindOptions",
    "BindCtx_GetRunningObjectTable",
    "BindCtx_RegisterObjectParam",
    "BindCtx_GetObjectParam",
    "BindCtx_EnumObjectParam",
    "BindCtx_RevokeObjectParam",
];

/// The bind contexts, by guest address: the process's
/// (`SharedState::ext`).
pub type BindContexts = std::collections::HashMap<u32, BindCtx>;

#[derive(Clone, Debug, Default)]
pub struct BindCtx {
    refs: u32,
    bound: Vec<u32>,
    params: Vec<(String, u32)>,
    /// BIND_OPTS2 as last set (cbStruct first).
    options: Vec<u8>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    if !METHODS.contains(&name) {
        return None;
    }
    Some(match name.split_once('_')?.1 {
        "AddRef" | "Release" | "ReleaseBoundObjects" => 1,
        "RegisterObjectBound" | "RevokeObjectBound" | "SetBindOptions" | "GetBindOptions"
        | "GetRunningObjectTable" | "EnumObjectParam" | "RevokeObjectParam" => 2,
        "QueryInterface" | "RegisterObjectParam" | "GetObjectParam" => 3,
        _ => return None,
    })
}

/// Call method `index` of a COM object.
fn method(memory: &mut dyn GuestMemory, object: u32, index: u32, args: &[u32]) -> u32 {
    let function = memory.read_u32(object).and_then(|vtable| memory.read_u32(vtable + index * 4));
    let mut all = vec![object];
    all.extend_from_slice(args);
    function.and_then(|f| memory.call_guest(f, &all)).unwrap_or(E_FAIL)
}

/// A new bind context, as `IBindCtx`.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let object = ctx.shared.borrow_mut().heap.alloc(4 + METHODS.len() as u32 * 4).unwrap_or(0);
    crate::win32::set_vtable(ctx, memory, object, METHODS);
    // BIND_OPTS2: cbStruct, grfFlags, grfMode (STGM_READWRITE), deadline, ...
    let mut options = vec![0u8; 32];
    options[0..4].copy_from_slice(&32u32.to_le_bytes());
    options[8..12].copy_from_slice(&2u32.to_le_bytes());
    ctx.shared.borrow_mut().ext.get_mut::<BindContexts>().insert(
        object,
        BindCtx {
            refs: 1,
            options,
            ..BindCtx::default()
        },
    );
    object
}

fn key(memory: &mut dyn GuestMemory, va: u32) -> String {
    unicode::wide_to_ansi(&unicode::read_wstr(memory, va)).iter().map(|&b| b as char).collect::<String>().to_ascii_lowercase()
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let this = args[0];
    if !ctx.shared.borrow().ext.get::<BindContexts>().contains_key(&this) {
        return Some(ApiOutcome::new(E_FAIL, count));
    }
    let value = match name.split_once('_')?.1 {
        "QueryInterface" => {
            let iid = memory.read_bytes(args[1], 16).unwrap_or_default();
            if iid == IID_IUNKNOWN || iid == IID_IBINDCTX {
                ctx.shared.borrow_mut().ext.get_mut::<BindContexts>().get_mut(&this).unwrap().refs += 1;
                let _ = memory.write_ptr(args[2], u64::from(this));
                S_OK
            } else {
                let _ = memory.write_ptr(args[2], 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => {
            let mut shared = ctx.shared.borrow_mut();
            let bc = shared.ext.get_mut::<BindContexts>().get_mut(&this).unwrap();
            bc.refs += 1;
            bc.refs
        }
        "Release" => {
            let refs = {
                let mut shared = ctx.shared.borrow_mut();
                let bc = shared.ext.get_mut::<BindContexts>().get_mut(&this).unwrap();
                bc.refs = bc.refs.saturating_sub(1);
                bc.refs
            };
            if refs == 0 {
                let bc = ctx.shared.borrow_mut().ext.get_mut::<BindContexts>().remove(&this).unwrap();
                for object in bc.bound.iter().chain(bc.params.iter().map(|(_, o)| o)) {
                    method(memory, *object, 2, &[]);
                }
                ctx.shared.borrow_mut().heap.free(this);
            }
            refs
        }
        "RegisterObjectBound" => {
            if args[1] == 0 {
                return Some(ApiOutcome::new(E_INVALIDARG, count));
            }
            method(memory, args[1], 1, &[]);
            ctx.shared.borrow_mut().ext.get_mut::<BindContexts>().get_mut(&this).unwrap().bound.push(args[1]);
            S_OK
        }
        "RevokeObjectBound" => {
            let found = {
                let mut shared = ctx.shared.borrow_mut();
                let bc = shared.ext.get_mut::<BindContexts>().get_mut(&this).unwrap();
                bc.bound.iter().position(|&o| o == args[1]).map(|i| bc.bound.remove(i))
            };
            match found {
                Some(object) => {
                    method(memory, object, 2, &[]);
                    S_OK
                }
                None => 0x8004_01E9, // MK_E_NOTBOUND
            }
        }
        "ReleaseBoundObjects" => {
            let bound = std::mem::take(&mut ctx.shared.borrow_mut().ext.get_mut::<BindContexts>().get_mut(&this).unwrap().bound);
            for object in bound {
                method(memory, object, 2, &[]);
            }
            S_OK
        }
        "SetBindOptions" => {
            let size = memory.read_u32(args[1]).unwrap_or(0).min(64);
            let data = memory.read_bytes(args[1], size as usize).unwrap_or_default();
            let mut shared = ctx.shared.borrow_mut();
            let options = &mut shared.ext.get_mut::<BindContexts>().get_mut(&this).unwrap().options;
            options[..data.len().min(32)].copy_from_slice(&data[..data.len().min(32)]);
            options[0..4].copy_from_slice(&32u32.to_le_bytes());
            S_OK
        }
        "GetBindOptions" => {
            let wanted = memory.read_u32(args[1]).unwrap_or(0).min(32) as usize;
            let options = ctx.shared.borrow().ext.get::<BindContexts>()[&this].options.clone();
            if wanted > 4 {
                let _ = memory.write_bytes(args[1] + 4, &options[4..wanted]);
            }
            S_OK
        }
        "GetRunningObjectTable" => crate::win32::dispatch_with_memory(
            ctx,
            memory,
            "OLE32.dll",
            &ImportName::ByName("GetRunningObjectTable".into()),
            &[0, args[1]],
            0,
        )
        .map(|o| o.value)
        .unwrap_or(E_FAIL),
        "RegisterObjectParam" => {
            let name = key(memory, args[1]);
            if args[2] != 0 {
                method(memory, args[2], 1, &[]);
            }
            let old = {
                let mut shared = ctx.shared.borrow_mut();
                let params = &mut shared.ext.get_mut::<BindContexts>().get_mut(&this).unwrap().params;
                let old = params.iter().position(|(k, _)| *k == name).map(|i| params.remove(i).1);
                params.push((name, args[2]));
                old
            };
            if let Some(old) = old.filter(|&o| o != 0) {
                method(memory, old, 2, &[]);
            }
            S_OK
        }
        "GetObjectParam" => {
            let name = key(memory, args[1]);
            let found = ctx.shared.borrow().ext.get::<BindContexts>()[&this].params.iter().find(|(k, _)| *k == name).map(|(_, o)| *o);
            match found {
                Some(object) if object != 0 => {
                    method(memory, object, 1, &[]);
                    let _ = memory.write_ptr(args[2], u64::from(object));
                    S_OK
                }
                _ => {
                    let _ = memory.write_ptr(args[2], 0);
                    E_FAIL
                }
            }
        }
        "RevokeObjectParam" => {
            let name = key(memory, args[1]);
            let old = {
                let mut shared = ctx.shared.borrow_mut();
                let params = &mut shared.ext.get_mut::<BindContexts>().get_mut(&this).unwrap().params;
                params.iter().position(|(k, _)| *k == name).map(|i| params.remove(i).1)
            };
            match old {
                Some(object) => {
                    if object != 0 {
                        method(memory, object, 2, &[]);
                    }
                    S_OK
                }
                None => E_FAIL,
            }
        }
        "EnumObjectParam" => {
            let _ = memory.write_u32(args[1], 0);
            E_NOTIMPL
        }
        _ => E_NOTIMPL,
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::{wide, Calls, Sparse};

    const ADD_REF: u64 = 0x9001;
    const RELEASE: u64 = 0x9002;

    /// A program's COM object at `at`: its vtable's QueryInterface,
    /// AddRef and Release.
    fn object(memory: &mut Calls, at: u32) -> u32 {
        let _ = memory.write_u32(at, at + 0x10);
        for (index, function) in [0x9000u32, ADD_REF as u32, RELEASE as u32].into_iter().enumerate() {
            let _ = memory.write_u32(at + 0x10 + index as u32 * 4, function);
        }
        at
    }

    /// The calls made of `function` on `object` since the last look.
    fn made(memory: &mut Calls, function: u64, object: u32) -> usize {
        let count = memory.calls.iter().filter(|(f, args)| *f == function && args.first() == Some(&u64::from(object))).count();
        memory.calls.retain(|(f, args)| !(*f == function && args.first() == Some(&u64::from(object))));
        count
    }

    /// Internet Explorer 5 opens a page through a URL moniker, which keeps
    /// its binding callback in the bind context as a named parameter
    /// (`_BSCB_Holder_`): the context holds a reference to each object it
    /// is given, by a name whose case does not count, and lets them go
    /// when they are revoked, replaced or it is released itself.
    #[test]
    fn a_bind_context_keeps_its_options_and_holds_its_objects_until_it_lets_go() {
        let ctx = ApiContext::default();
        let mut m = Calls::new(Sparse::new(4));
        let call = |m: &mut Calls, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).value;
        const OUT: u32 = 0x100;
        const IID: u32 = 0x200;
        const OPTIONS: u32 = 0x300;
        const NAME: u32 = 0x400;
        const UPPER: u32 = 0x500;
        let context = create(&ctx, &mut m);
        assert_ne!(context, 0);
        let _ = m.write_bytes(IID, &IID_IBINDCTX);
        assert_eq!(call(&mut m, "BindCtx_QueryInterface", &[context, IID, OUT]), S_OK);
        assert_eq!(m.read_u32(OUT), Some(context));
        assert_eq!(call(&mut m, "BindCtx_Release", &[context]), 1);
        let _ = m.write_bytes(IID, &[0x7F; 16]);
        assert_eq!(call(&mut m, "BindCtx_QueryInterface", &[context, IID, OUT]), E_NOINTERFACE);
        assert_eq!(m.read_u32(OUT), Some(0));

        // BIND_OPTS { cbStruct, grfFlags, grfMode, dwTickCountDeadline }:
        // STGM_READWRITE to begin with; what is set comes back, as much
        // as the caller's structure holds.
        let _ = m.write_u32(OPTIONS, 16);
        assert_eq!(call(&mut m, "BindCtx_GetBindOptions", &[context, OPTIONS]), S_OK);
        assert_eq!([m.read_u32(OPTIONS + 4), m.read_u32(OPTIONS + 8), m.read_u32(OPTIONS + 12)], [Some(0), Some(2), Some(0)]);
        for (index, value) in [16u32, 1, 0x12, 5000].into_iter().enumerate() {
            let _ = m.write_u32(OPTIONS + index as u32 * 4, value);
        }
        assert_eq!(call(&mut m, "BindCtx_SetBindOptions", &[context, OPTIONS]), S_OK);
        let _ = m.write_bytes(OPTIONS, &[0; 16]);
        let _ = m.write_u32(OPTIONS, 12);
        assert_eq!(call(&mut m, "BindCtx_GetBindOptions", &[context, OPTIONS]), S_OK);
        assert_eq!([m.read_u32(OPTIONS + 4), m.read_u32(OPTIONS + 8), m.read_u32(OPTIONS + 12)], [Some(1), Some(0x12), Some(0)]);

        // Named parameters.
        let (first, second) = (object(&mut m, 0x5000), object(&mut m, 0x6000));
        let _ = m.write_bytes(NAME, &wide("_BSCB_Holder_"));
        let _ = m.write_bytes(UPPER, &wide("_bscb_holder_"));
        assert_eq!(call(&mut m, "BindCtx_RegisterObjectParam", &[context, NAME, first]), S_OK);
        assert_eq!(made(&mut m, ADD_REF, first), 1);
        assert_eq!(call(&mut m, "BindCtx_GetObjectParam", &[context, UPPER, OUT]), S_OK);
        assert_eq!(m.read_u32(OUT), Some(first));
        assert_eq!(made(&mut m, ADD_REF, first), 1, "the caller gets a reference of its own");
        assert_eq!(call(&mut m, "BindCtx_RegisterObjectParam", &[context, UPPER, second]), S_OK);
        assert_eq!((made(&mut m, ADD_REF, second), made(&mut m, RELEASE, first)), (1, 1), "the one it replaces goes");
        assert_eq!(call(&mut m, "BindCtx_RevokeObjectParam", &[context, NAME]), S_OK);
        assert_eq!(made(&mut m, RELEASE, second), 1);
        assert_eq!(call(&mut m, "BindCtx_RevokeObjectParam", &[context, NAME]), E_FAIL);
        assert_eq!(call(&mut m, "BindCtx_GetObjectParam", &[context, NAME, OUT]), E_FAIL);
        assert_eq!(m.read_u32(OUT), Some(0));
        assert_eq!(call(&mut m, "BindCtx_EnumObjectParam", &[context, OUT]), E_NOTIMPL);

        // Bound objects.
        assert_eq!(call(&mut m, "BindCtx_RegisterObjectBound", &[context, 0]), E_INVALIDARG);
        assert_eq!(call(&mut m, "BindCtx_RegisterObjectBound", &[context, first]), S_OK);
        assert_eq!(call(&mut m, "BindCtx_RegisterObjectBound", &[context, second]), S_OK);
        assert_eq!((made(&mut m, ADD_REF, first), made(&mut m, ADD_REF, second)), (1, 1));
        assert_eq!(call(&mut m, "BindCtx_RevokeObjectBound", &[context, first]), S_OK);
        assert_eq!(made(&mut m, RELEASE, first), 1);
        assert_eq!(call(&mut m, "BindCtx_RevokeObjectBound", &[context, first]), 0x8004_01E9, "MK_E_NOTBOUND");
        assert_eq!(call(&mut m, "BindCtx_ReleaseBoundObjects", &[context]), S_OK);
        assert_eq!(made(&mut m, RELEASE, second), 1);

        // The last release lets go of what it still holds, and it is gone.
        assert_eq!(call(&mut m, "BindCtx_RegisterObjectParam", &[context, NAME, first]), S_OK);
        assert_eq!(call(&mut m, "BindCtx_RegisterObjectBound", &[context, second]), S_OK);
        assert_eq!(call(&mut m, "BindCtx_AddRef", &[context]), 2);
        assert_eq!(call(&mut m, "BindCtx_Release", &[context]), 1);
        assert_eq!((made(&mut m, RELEASE, first), made(&mut m, RELEASE, second)), (0, 0));
        assert_eq!(call(&mut m, "BindCtx_Release", &[context]), 0);
        assert_eq!((made(&mut m, RELEASE, first), made(&mut m, RELEASE, second)), (1, 1));
        assert_eq!(call(&mut m, "BindCtx_AddRef", &[context]), E_FAIL);
    }
}
