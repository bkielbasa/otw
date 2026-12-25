//! `Windows.Security.Credentials.KeyCredentialManager`: Windows Hello's
//! key credentials. KeePassXC 2.8 asks `IsSupportedAsync` before it
//! unlocks a database; with the class unregistered its C++/WinRT code
//! threw `hresult_class_not_registered` and the program ended (#1916).
//!
//! As a Windows runner without Windows Hello answers (measured, the
//! `qt1916w` probe; `testdata/keycred-windows.txt`): the factory gives
//! IKeyCredentialManagerStatics, `ActivateInstance` is E_NOTIMPL, and
//! `IsSupportedAsync` gives an IAsyncOperation<bool> that is still
//! Started when it is handed out and completes with `false`. Its
//! Completed handler is called once, on another thread, with status
//! Completed; setting a second one is E_ILLEGAL_DELEGATE_ASSIGNMENT, and
//! after Close GetResults is E_ILLEGAL_METHOD_CALL.
//!
//! The operation completes when the program first looks at its status or
//! gives it a handler (no host timing): it is Started before that.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{interface, put_ptr, Kind, State, S_OK};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// The class's name.
pub const CLASS: &str = "Windows.Security.Credentials.KeyCredentialManager";

pub const STATICS_IID: &str = "6aac468b-0ef1-4ce0-8290-4106da6a63b5";
pub const OPERATION_IID: &str = "cdb5efb3-5788-509d-9be1-71ccb8a3362a";
pub const INFO_IID: &str = "00000036-0000-0000-c000-000000000046";

/// IKeyCredentialManagerStatics' methods, after IInspectable's.
pub const STATICS: &[&str] = &["IsSupportedAsync", "RenewAttestationAsync", "RequestCreateAsync", "OpenAsync", "DeleteAsync"];
/// IAsyncOperation<bool>'s.
pub const OPERATION: &[&str] = &["put_Completed", "get_Completed", "GetResults"];
/// IAsyncInfo's.
pub const INFO: &[&str] = &["get_Id", "get_Status", "get_ErrorCode", "Cancel", "Close"];

/// What GetRuntimeClassName names an operation.
const OPERATION_CLASS: &str = "Windows.Foundation.IAsyncOperation`1<Boolean>";

const E_NOTIMPL: u64 = 0x8000_4001;
const E_POINTER: u64 = 0x8000_4003;
const E_ILLEGAL_METHOD_CALL: u64 = 0x8000_000E;
const E_ILLEGAL_DELEGATE_ASSIGNMENT: u64 = 0x8000_0018;

/// AsyncStatus.
const STARTED: u32 = 0;
const COMPLETED: u32 = 1;

/// An IAsyncOperation<bool> handed out.
#[derive(Debug, Default, Clone)]
pub struct Operation {
    id: u32,
    status: u32,
    /// The program's IAsyncOperationCompletedHandler<bool> (0: none yet).
    handler: u64,
    closed: bool,
    value: bool,
}

/// The 32-bit stack slots of the methods not taking `(this, &out)`.
pub fn arg_count32(method: &str) -> Option<usize> {
    Some(match method {
        "Cancel" | "Close" => 1,
        "OpenAsync" | "DeleteAsync" => 3,
        "RequestCreateAsync" => 4,
        _ => return None,
    })
}

/// The `index`th method of a program's object. The object and its vtable
/// whole: a 64-bit program's completion handler may be above 4 GiB, and
/// cut, its AddRef, Release and Invoke were read from the wrong place
/// (#2028).
fn guest_method(memory: &mut dyn GuestMemory, object: u64, index: u32) -> u64 {
    let size = u64::from(memory.ptr_size());
    let vtable = memory.read_ptr_at(object).unwrap_or(0);
    if vtable == 0 {
        return 0;
    }
    memory.read_ptr_at(vtable + u64::from(index) * size).unwrap_or(0)
}

fn operation(ctx: &ApiContext, object: u32) -> Option<Operation> {
    ctx.shared.borrow().ext.get::<State>().operations.get(&object).cloned()
}

fn update(ctx: &ApiContext, object: u32, change: impl FnOnce(&mut Operation)) {
    if let Some(op) = ctx.shared.borrow_mut().ext.get_mut::<State>().operations.get_mut(&object) {
        change(op);
    }
}

/// A new IAsyncOperation<bool>, Started, that ends with `value`.
fn new_operation(ctx: &ApiContext, memory: &mut dyn GuestMemory, value: bool) -> u32 {
    let object = interface(ctx, memory, 0, Kind::AsyncBool);
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    let id = state.operations.len() as u32 + 1;
    state.operations.insert(object, Operation { id, status: STARTED, handler: 0, closed: false, value });
    object
}

/// A method of the class's objects (None: IUnknown's and IInspectable's
/// shared answers, or not one of these objects).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, kind: Kind, method: &str, a: &[u64]) -> Option<u64> {
    // The program's outs whole (a 64-bit program's may be above 4 GiB, and
    // one at a multiple of 4 GiB is not NULL, #2028).
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    match (kind, method) {
        (Kind::CredFactory, "ActivateInstance") => {
            put_ptr(memory, arg(1), 0);
            Some(E_NOTIMPL)
        }
        (Kind::CredStatics, "IsSupportedAsync") => {
            if arg(1) == 0 {
                return Some(E_POINTER);
            }
            let op = new_operation(ctx, memory, false);
            put_ptr(memory, arg(1), u64::from(op));
            Some(S_OK)
        }
        // Creating, opening or deleting a key needs Windows Hello, which
        // IsSupportedAsync said is not there.
        (Kind::CredStatics, "RenewAttestationAsync") => {
            put_ptr(memory, arg(1), 0);
            Some(E_NOTIMPL)
        }
        (Kind::CredStatics, "RequestCreateAsync") => {
            put_ptr(memory, arg(3), 0);
            Some(E_NOTIMPL)
        }
        (Kind::CredStatics, "OpenAsync" | "DeleteAsync") => {
            put_ptr(memory, arg(2), 0);
            Some(E_NOTIMPL)
        }
        (Kind::AsyncBool | Kind::AsyncInfo, "GetRuntimeClassName") => {
            let name = crate::win32::nt::new_hstring(ctx, memory, OPERATION_CLASS);
            put_ptr(memory, arg(1), u64::from(name));
            Some(S_OK)
        }
        (Kind::AsyncBool, "put_Completed") => Some(put_completed(ctx, memory, object, arg(1))),
        (Kind::AsyncBool, "get_Completed") => {
            let handler = operation(ctx, object)?.handler;
            if handler != 0 {
                hold(memory, handler);
            }
            put_ptr(memory, arg(1), handler);
            Some(S_OK)
        }
        (Kind::AsyncBool, "GetResults") => {
            let op = operation(ctx, object)?;
            if op.closed || op.status != COMPLETED {
                return Some(E_ILLEGAL_METHOD_CALL);
            }
            if arg(1) != 0 {
                let _ = memory.write_bytes_at(arg(1), &[u8::from(op.value)]);
            }
            Some(S_OK)
        }
        (Kind::AsyncInfo, "get_Id") => {
            let op = operation(ctx, object)?;
            let _ = memory.write_u32_at(arg(1), op.id);
            Some(S_OK)
        }
        (Kind::AsyncInfo, "get_Status") => {
            let op = operation(ctx, object)?;
            let _ = memory.write_u32_at(arg(1), op.status);
            // Looked at once, it has finished by the next look.
            update(ctx, object, |op| op.status = COMPLETED);
            Some(S_OK)
        }
        (Kind::AsyncInfo, "get_ErrorCode") => {
            let _ = memory.write_u32_at(arg(1), 0);
            Some(S_OK)
        }
        (Kind::AsyncInfo, "Cancel") => Some(S_OK),
        (Kind::AsyncInfo, "Close") => {
            update(ctx, object, |op| op.closed = true);
            Some(S_OK)
        }
        _ => None,
    }
}

/// AddRef of a program's object.
fn hold(memory: &mut dyn GuestMemory, object: u64) {
    let add_ref = guest_method(memory, object, 1);
    if add_ref != 0 {
        let _ = memory.call_guest_at(add_ref, &[object]);
    }
}

/// put_Completed(handler): the operation completes and the handler's
/// Invoke(operation, Completed) runs on a thread of its own.
fn put_completed(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, handler: u64) -> u64 {
    let Some(op) = operation(ctx, object) else {
        return E_ILLEGAL_METHOD_CALL;
    };
    if op.handler != 0 {
        return E_ILLEGAL_DELEGATE_ASSIGNMENT;
    }
    if handler == 0 {
        return E_POINTER;
    }
    hold(memory, handler);
    update(ctx, object, |op| {
        op.handler = handler;
        op.status = COMPLETED;
    });
    // IAsyncOperationCompletedHandler::Invoke: the fourth method.
    let invoke = guest_method(memory, handler, 3);
    if invoke != 0 {
        let call = [handler, u64::from(object), u64::from(COMPLETED)];
        if !crate::win32::workers::submit_call(ctx, memory, invoke, &call) {
            let _ = memory.call_guest_at(invoke, &call);
        }
    }
    S_OK
}

#[cfg(test)]
mod tests;
