//! KTMW32: kernel transactions. Firefox makes one around the registry
//! keys it writes together (CreateTransaction, RegCreateKeyTransactedW,
//! CommitTransaction): what is written in a transaction is seen by
//! nobody else until it commits, and then all at once (`registry`).
//! Transactions cover the registry only; transacted file functions are
//! not provided.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

pub const DLL: &str = "ktmw32.dll";

const INVALID_HANDLE_VALUE: u32 = u32::MAX;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        // (attributes, unit of work, options, isolation level, isolation
        // flags, timeout, description).
        "CreateTransaction" => 7,
        "CommitTransaction" | "RollbackTransaction" | "CommitTransactionAsync" | "RollbackTransactionAsync" => 1,
        _ => return None,
    })
}

pub fn dispatch<M: GuestMemory + ?Sized>(ctx: &ApiContext, _memory: &mut M, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let pid = ctx.shared.borrow().pid;
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let done = |result: Result<(), u32>| {
        if let Err(code) = result {
            ctx.shared.borrow_mut().last_error = code;
        }
        ok(u32::from(result.is_ok()))
    };
    match name {
        "CreateTransaction" => {
            let handle = ctx.shared.borrow_mut().alloc_handle();
            if handle == INVALID_HANDLE_VALUE {
                return ok(INVALID_HANDLE_VALUE);
            }
            crate::win32::registry::create_transaction(pid, handle);
            ok(handle)
        }
        // The asynchronous forms are done by the time they return.
        "CommitTransaction" | "CommitTransactionAsync" => done(crate::win32::registry::commit_transaction(pid, args[0])),
        "RollbackTransaction" | "RollbackTransactionAsync" => done(crate::win32::registry::rollback_transaction(pid, args[0])),
        _ => None,
    }
}
