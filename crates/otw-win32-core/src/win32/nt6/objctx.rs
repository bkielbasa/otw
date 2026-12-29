//! COM's object contexts (OLE32): `CoGetContextToken` and
//! `CoGetObjectContext` give the context object of the calling thread's
//! apartment. The .NET runtime keys each runtime callable wrapper (the
//! managed side of a COM object) by it, so every COM object handed to
//! .NET code asks for it (#466: UIAutomationCore's reserved values for
//! WPF's automation peers).
//!
//! Each context is a token and little more: one per single-threaded
//! apartment (per thread) and one for the multithreaded apartment, which a
//! thread outside any apartment joins implicitly once some thread has made
//! it. Its interfaces are those Windows' answers but IMarshal:
//! IObjContext (which is the object's IUnknown), IContextCallback (whose
//! callback runs in the context's apartment, #1674) and
//! IComThreadingInfo (which answers for the calling thread).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::apartment::Ended;
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const CO_E_NOTINITIALIZED: u64 = 0x8004_01F0;
const RPC_E_CALL_COMPLETE: u64 = 0x8001_0117;

/// {xxxxxxxx-0000-0000-C000-000000000046}
const fn ole_guid(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}
const IID_IUNKNOWN: [u8; 16] = ole_guid(0);
const IID_IOBJCONTEXT: [u8; 16] = ole_guid(0x1C6);
/// {000001da-0000-0000-C000-000000000046}
const IID_ICONTEXTCALLBACK: [u8; 16] = ole_guid(0x1DA);
/// {000001ce-0000-0000-C000-000000000046}
const IID_ICOMTHREADINGINFO: [u8; 16] = ole_guid(0x1CE);

/// The three interfaces' methods, in vtable order: each interface
/// pointer of a context object is one of its slots.
const OBJ_CONTEXT: &[&str] = &[
    "ObjCtx_QueryInterface",
    "ObjCtx_AddRef",
    "ObjCtx_Release",
    // IContext
    "ObjCtx_SetProperty",
    "ObjCtx_RemoveProperty",
    "ObjCtx_GetProperty",
    "ObjCtx_EnumContextProps",
    // IObjContext
    "ObjCtx_Reserved1",
    "ObjCtx_Reserved2",
    "ObjCtx_Reserved3",
    "ObjCtx_Reserved4",
    "ObjCtx_Reserved5",
    "ObjCtx_Reserved6",
    "ObjCtx_Reserved7",
];
const CONTEXT_CALLBACK: &[&str] = &["CtxCallback_QueryInterface", "CtxCallback_AddRef", "CtxCallback_Release", "CtxCallback_ContextCallback"];
const THREADING_INFO: &[&str] = &[
    "CtxThreading_QueryInterface",
    "CtxThreading_AddRef",
    "CtxThreading_Release",
    "CtxThreading_GetCurrentApartmentType",
    "CtxThreading_GetCurrentThreadType",
    "CtxThreading_GetCurrentLogicalThreadId",
    "CtxThreading_SetCurrentLogicalThreadId",
];

/// Every method, for the process image's entry points.
pub fn methods() -> impl Iterator<Item = &'static &'static str> {
    OBJ_CONTEXT.iter().chain(CONTEXT_CALLBACK).chain(THREADING_INFO)
}

/// A context object: where it is and its reference count (what AddRef and
/// Release answer; it is never freed).
#[derive(Debug, Default, Clone, Copy)]
pub struct Context {
    object: u32,
    refs: u32,
}

/// The apartment the multithreaded one is kept under (thread IDs are not 0).
const MTA: u32 = 0;

pub fn arg_count(name: &str) -> Option<usize> {
    if matches!(name, "CoGetContextToken") {
        return Some(1);
    }
    if matches!(name, "CoGetObjectContext" | "CoGetCallContext") {
        return Some(2);
    }
    if !methods().any(|m| *m == name) {
        return None;
    }
    Some(match name.split_once('_')?.1 {
        "QueryInterface" => 3,
        "ContextCallback" => 6,
        "SetProperty" | "GetProperty" => 4,
        "RemoveProperty" | "EnumContextProps" | "GetCurrentApartmentType" | "GetCurrentThreadType"
        | "GetCurrentLogicalThreadId" | "SetCurrentLogicalThreadId" => 2,
        _ => 1,
    })
}

/// The calling thread's apartment: its own thread ID for a
/// single-threaded one, [`MTA`] for the multithreaded one (joined, or
/// implicitly while a thread of the program is in it, or one of OTW's own
/// threads of it, #1669); None outside any.
pub(crate) fn apartment(ctx: &ApiContext, thread: u32) -> Option<u32> {
    let joined = ctx.shared.borrow().nt.apartments.get(&thread).copied();
    match joined {
        Some(0) => Some(thread),
        Some(_) => Some(MTA),
        None => (super::apartment::is_worker(ctx, thread) || super::apartment::mta_alive(ctx)).then_some(MTA),
    }
}

/// The apartment's context object, made the first time it is asked for.
fn context(ctx: &ApiContext, memory: &mut dyn GuestMemory, apartment: u32) -> u32 {
    if let Some(found) = ctx.shared.borrow().nt6.contexts.get(&apartment) {
        return found.object;
    }
    let size = memory.ptr_size();
    let object = ctx.shared.borrow_mut().heap.alloc(3 * size).unwrap_or(0);
    if object == 0 {
        return 0;
    }
    for (index, names) in [OBJ_CONTEXT, CONTEXT_CALLBACK, THREADING_INFO].into_iter().enumerate() {
        crate::win32::set_vtable(ctx, memory, object + index as u32 * size, names);
    }
    ctx.shared.borrow_mut().nt6.contexts.insert(apartment, Context { object, refs: 0 });
    object
}

/// The context object an interface pointer of one belongs to, and its
/// apartment.
fn owner(ctx: &ApiContext, memory: &dyn GuestMemory, this: u32) -> Option<(u32, u32)> {
    let size = memory.ptr_size();
    let shared = ctx.shared.borrow();
    shared.nt6.contexts.iter().find(|(_, c)| this >= c.object && this < c.object + 3 * size).map(|(&apartment, c)| (c.object, apartment))
}

fn add_ref(ctx: &ApiContext, object: u32, by: i32) -> u64 {
    let mut shared = ctx.shared.borrow_mut();
    let Some(context) = shared.nt6.contexts.values_mut().find(|c| c.object == object) else {
        return 0;
    };
    context.refs = context.refs.saturating_add_signed(by);
    u64::from(context.refs)
}

/// QueryInterface of the context `object`: writes the interface (or a
/// null pointer) at `out`.
fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, iid: u64, out: u64) -> u64 {
    let wanted = memory.read_bytes_at(iid, 16).unwrap_or_default();
    let size = memory.ptr_size();
    let interface = match <[u8; 16]>::try_from(wanted.as_slice()).unwrap_or([0; 16]) {
        IID_IUNKNOWN | IID_IOBJCONTEXT => Some(object),
        IID_ICONTEXTCALLBACK => Some(object + size),
        IID_ICOMTHREADINGINFO => Some(object + 2 * size),
        _ => None,
    };
    let _ = write_ptr_at(memory, out, interface.unwrap_or(0));
    match interface {
        Some(_) => {
            add_ref(ctx, object, 1);
            S_OK
        }
        None => E_NOINTERFACE,
    }
}

fn write_ptr_at(memory: &mut dyn GuestMemory, at: u64, value: u32) -> Option<()> {
    let bytes = u64::from(value).to_le_bytes();
    memory.write_bytes_at(at, &bytes[..memory.ptr_size() as usize])
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        // (&token): the context's address, not counted.
        "CoGetContextToken" => {
            if a[0] == 0 {
                return Some(E_POINTER);
            }
            let Some(apartment) = apartment(ctx, memory.current_thread()) else {
                return Some(CO_E_NOTINITIALIZED);
            };
            let object = context(ctx, memory, apartment);
            if object == 0 {
                return Some(E_OUTOFMEMORY);
            }
            let bytes = u64::from(object).to_le_bytes();
            let _ = memory.write_bytes_at(a[0], &bytes[..memory.ptr_size() as usize]);
            S_OK
        }
        // (interface, &object): the context of the call the thread is
        // serving. Outside one it is RPC_E_CALL_COMPLETE whatever is asked
        // for, in an apartment or not, and the pointer is left as it was
        // (`pool2834.c`, #2834). Inside a call from another apartment
        // Windows gives an object with IServerSecurity; OTW has none yet
        // and answers as outside.
        "CoGetCallContext" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            RPC_E_CALL_COMPLETE
        }
        // (interface, &object): the context's interface, counted.
        "CoGetObjectContext" => {
            if a[1] == 0 {
                return Some(E_POINTER);
            }
            let Some(apartment) = apartment(ctx, memory.current_thread()) else {
                let _ = write_ptr_at(memory, a[1], 0);
                return Some(CO_E_NOTINITIALIZED);
            };
            let object = context(ctx, memory, apartment);
            if object == 0 {
                let _ = write_ptr_at(memory, a[1], 0);
                return Some(E_OUTOFMEMORY);
            }
            query(ctx, memory, object, a[0], a[1])
        }
        _ => {
            // Only the context's own methods (another object's, such as
            // `TypeLib_Release`, are not its: #591).
            if !methods().any(|m| *m == name) {
                return None;
            }
            let (_, method) = name.split_once('_')?;
            let Some((object, apartment)) = owner(ctx, memory, a[0] as u32) else {
                return Some(E_INVALIDARG);
            };
            match method {
                "QueryInterface" => query(ctx, memory, object, a[1], a[2]),
                "AddRef" => add_ref(ctx, object, 1),
                "Release" => add_ref(ctx, object, -1),
                // (callback, its data, interface, method, object): the
                // callback called with its data in the context's apartment
                // (#1674, the `cbk` lines): at once when the caller is in
                // it, else there, the caller waiting as for a call through
                // a proxy; whatever the interface and method. Its HRESULT
                // is the call's; of an apartment that ended,
                // RPC_E_DISCONNECTED.
                "ContextCallback" => {
                    if a[1] == 0 {
                        return Some(E_INVALIDARG);
                    }
                    match super::apartment::call_in(ctx, memory, apartment, a[1], &[a[2]], &[]) {
                        Ended::Done(hr) => hr & 0xFFFF_FFFF,
                        // (Made again when the thread is back.)
                        Ended::Again => 0,
                        Ended::Died | Ended::Disconnected => super::apartment::RPC_E_DISCONNECTED,
                    }
                }
                // The calling thread's apartment, not the context's (the
                // `cbk ... info` lines): APTTYPE_STA 0 (APTTYPE_MAINSTA 3
                // on the process's first thread), APTTYPE_MTA 1.
                "GetCurrentApartmentType" => {
                    let kind = match super::apartment::apartment_type(ctx, memory.current_thread()) {
                        Some((kind, _)) => kind,
                        None if apartment == MTA => 1,
                        None if crate::win32::sync::is_main_thread(ctx, apartment) => 3,
                        None => 0,
                    };
                    let _ = memory.write_bytes_at(a[1], &u32::to_le_bytes(kind));
                    S_OK
                }
                // THDTYPE_BLOCKMESSAGES 0 in the multithreaded apartment,
                // THDTYPE_PROCESSMESSAGES 1 in a single-threaded one (the
                // calling thread's).
                "GetCurrentThreadType" => {
                    let sta = match super::apartment::apartment_type(ctx, memory.current_thread()) {
                        Some((kind, _)) => kind != 1,
                        None => apartment != MTA,
                    };
                    let _ = memory.write_bytes_at(a[1], &u32::to_le_bytes(u32::from(sta)));
                    S_OK
                }
                // Context properties and logical thread IDs: none kept.
                _ => E_NOTIMPL,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{x64, Calls};
    use super::*;

    fn call(ctx: &ApiContext, memory: &mut Calls, thread: u32, name: &str, args: &[u64]) -> u64 {
        struct On<'a>(&'a mut Calls, u32);
        impl GuestMemory for On<'_> {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.0.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 {
                self.0.ptr_size()
            }
            fn current_thread(&self) -> u32 {
                self.1
            }
            fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
                self.0.call_guest_at(func, args)
            }
        }
        assert!(arg_count(name).is_some(), "{name}");
        super::call(ctx, &mut On(memory, thread), name, args).unwrap_or_else(|| panic!("{name}"))
    }

    const TOKEN: u64 = 0x100;
    const OUT: u64 = 0x110;
    const IIDS: u64 = 0x200;

    fn iid(index: u64) -> u64 {
        IIDS + 16 * index
    }

    fn setup() -> (ApiContext, Calls) {
        let (ctx, sparse) = x64();
        let mut memory = Calls::new(sparse);
        // IUnknown, IContextCallback, IObjContext, IComThreadingInfo,
        // IMarshal, IAgileObject, IDispatch.
        let agile = [0x94, 0x2B, 0xEA, 0x94, 0xCC, 0xE9, 0xE0, 0x49, 0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90];
        for (index, guid) in [IID_IUNKNOWN, IID_ICONTEXTCALLBACK, IID_IOBJCONTEXT, IID_ICOMTHREADINGINFO, ole_guid(3), agile, ole_guid(0x2_0400)].iter().enumerate() {
            memory.write_bytes(iid(index as u64) as u32, guid).unwrap();
        }
        (ctx, memory)
    }

    fn token(ctx: &ApiContext, memory: &mut Calls, thread: u32) -> (u64, u64) {
        memory.write_u64(TOKEN as u32, 0x1111).unwrap();
        let result = call(ctx, memory, thread, "CoGetContextToken", &[TOKEN]);
        (result, memory.read_u64(TOKEN as u32).unwrap())
    }

    fn join(ctx: &ApiContext, thread: u32, kind: u32) {
        ctx.shared.borrow_mut().nt.apartments.insert(thread, kind);
    }

    #[test]
    fn outside_a_call_there_is_no_call_context() {
        // As pool2834.c's `context` round (Server 2025 and 2022, x86 and
        // x64): the same in no apartment, a single-threaded one and the
        // multithreaded one, for any interface; the pointer is not touched.
        let (ctx, mut memory) = setup();
        join(&ctx, 2, 1);
        memory.write_u64(OUT as u32, 0x77).unwrap();
        for thread in [1, 2] {
            for index in 0..7 {
                assert_eq!(call(&ctx, &mut memory, thread, "CoGetCallContext", &[iid(index), OUT]), 0x8001_0117);
            }
            assert_eq!(call(&ctx, &mut memory, thread, "CoGetCallContext", &[iid(0), 0]), 0x8007_0057);
        }
        assert_eq!(memory.read_u64(OUT as u32), Some(0x77));
        assert_eq!(arg_count("CoGetCallContext"), Some(2));
    }

    #[test]
    fn outside_an_apartment_there_is_no_context() {
        // Windows 10.0.26100 (scripts/windows-oracle/objctx.cpp): before
        // CoInitializeEx, CO_E_NOTINITIALIZED; the token is left as it
        // was, the object pointer made null. What .NET's runtime got on
        // every thread (#466), and threw for an InvalidCastException.
        let (ctx, mut memory) = setup();
        assert_eq!(token(&ctx, &mut memory, 1), (CO_E_NOTINITIALIZED, 0x1111));
        memory.write_u64(OUT as u32, 0x2222).unwrap();
        assert_eq!(call(&ctx, &mut memory, 1, "CoGetObjectContext", &[iid(0), OUT]), CO_E_NOTINITIALIZED);
        assert_eq!(memory.read_u64(OUT as u32), Some(0));
    }

    #[test]
    fn each_single_threaded_apartment_has_a_context_and_the_multithreaded_one_is_shared() {
        // Windows: in an apartment, S_OK; the token is the object
        // CoGetObjectContext(IID_IUnknown) gives; a second single-threaded
        // apartment's is another; a thread that joined no apartment while
        // the multithreaded one is there gets that one's.
        let (ctx, mut memory) = setup();
        join(&ctx, 1, 0);
        let (result, sta) = token(&ctx, &mut memory, 1);
        assert_eq!(result, S_OK);
        assert_ne!(sta, 0);
        assert_eq!(call(&ctx, &mut memory, 1, "CoGetObjectContext", &[iid(0), OUT]), S_OK);
        assert_eq!(memory.read_u64(OUT as u32), Some(sta));
        assert_eq!(token(&ctx, &mut memory, 1).1, sta, "the same each call");
        join(&ctx, 2, 0);
        let sta2 = token(&ctx, &mut memory, 2).1;
        assert!(sta2 != 0 && sta2 != sta);
        assert_eq!(token(&ctx, &mut memory, 3).0, CO_E_NOTINITIALIZED, "no multithreaded apartment yet");
        join(&ctx, 4, 1);
        let mta = token(&ctx, &mut memory, 4).1;
        assert!(mta != 0 && mta != sta && mta != sta2);
        assert_eq!(token(&ctx, &mut memory, 3), (S_OK, mta), "implicitly in the multithreaded apartment");
    }

    #[test]
    fn the_context_answers_its_interfaces_and_counts_references() {
        // Windows: QueryInterface for IUnknown and IObjContext gives the
        // object itself, IContextCallback and IComThreadingInfo other
        // pointers, IAgileObject and IDispatch E_NOINTERFACE and null
        // (IMarshal too on OTW, which marshals nothing between
        // apartments). After CoGetObjectContext, AddRef answers 2, 3 and
        // Release 2, 1.
        let (ctx, mut memory) = setup();
        join(&ctx, 1, 0);
        assert_eq!(call(&ctx, &mut memory, 1, "CoGetObjectContext", &[iid(0), OUT]), S_OK);
        let object = memory.read_u64(OUT as u32).unwrap();
        let query = |memory: &mut Calls, this: u64, index: u64| {
            memory.write_u64(OUT as u32, 0x3333).unwrap();
            let result = call(&ctx, memory, 1, "ObjCtx_QueryInterface", &[this, iid(index), OUT]);
            let out = memory.read_u64(OUT as u32).unwrap();
            if result == S_OK {
                call(&ctx, memory, 1, "ObjCtx_Release", &[out]);
            }
            (result, out)
        };
        assert_eq!(query(&mut memory, object, 0), (S_OK, object));
        assert_eq!(query(&mut memory, object, 2), (S_OK, object));
        let (result, callback) = query(&mut memory, object, 1);
        assert!(result == S_OK && callback != object);
        let (result, threading) = query(&mut memory, object, 3);
        assert!(result == S_OK && threading != object && threading != callback);
        for index in [4, 5, 6] {
            assert_eq!(query(&mut memory, object, index), (E_NOINTERFACE, 0), "{index}");
        }
        // Each interface's QueryInterface reaches the same object.
        assert_eq!(query(&mut memory, threading, 1), (S_OK, callback));
        assert_eq!(call(&ctx, &mut memory, 1, "ObjCtx_AddRef", &[object]), 2);
        assert_eq!(call(&ctx, &mut memory, 1, "CtxCallback_AddRef", &[callback]), 3);
        assert_eq!(call(&ctx, &mut memory, 1, "ObjCtx_Release", &[object]), 2);
        assert_eq!(call(&ctx, &mut memory, 1, "CtxThreading_Release", &[threading]), 1);
        // The main thread's single-threaded apartment; message-processing.
        assert_eq!(call(&ctx, &mut memory, 1, "CtxThreading_GetCurrentThreadType", &[threading, OUT]), S_OK);
        assert_eq!(memory.read_u32(OUT as u32), Some(1));
    }

    #[test]
    fn context_callback_runs_the_callback_at_once() {
        // Windows: IContextCallback::ContextCallback from inside the
        // context calls the callback on the calling thread, with its data,
        // and returns what it returns (0x12345 there).
        let (ctx, mut memory) = setup();
        join(&ctx, 1, 0);
        assert_eq!(call(&ctx, &mut memory, 1, "CoGetObjectContext", &[iid(1), OUT]), S_OK);
        let callback = memory.read_u64(OUT as u32).unwrap();
        memory.result = 0x12345;
        assert_eq!(call(&ctx, &mut memory, 1, "CtxCallback_ContextCallback", &[callback, 0x7000, 0x7100, iid(6), 3, 0]), 0x12345);
        assert_eq!(memory.calls, vec![(0x7000, vec![0x7100])]);
    }
}
