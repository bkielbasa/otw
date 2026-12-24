//! SetNamedPipeHandleState, GetNamedPipeHandleState and GetNamedPipeInfo
//! of a handle that is no pipe (#1838). As measured (`pipe1518.c` round
//! n1838, Server 2025 and 2022, x64 and x86 alike): INVALID_HANDLE_VALUE
//! (what SumatraPDF's installer passes after a CreateFile of a pipe no one
//! serves), NULL and an event fail with ERROR_INVALID_HANDLE, a file with
//! ERROR_INVALID_PARAMETER (NtSetInformationFile's
//! STATUS_INVALID_PARAMETER: a file object of another kind), their outputs
//! untouched.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The error a pipe call of `handle`, which is no pipe end, fails with.
pub(super) fn error(ctx: &ApiContext, handle: u32) -> u32 {
    let me = pid(ctx);
    let file = {
        let shared = ctx.shared.borrow();
        shared.files.contains_key(&handle) || shared.file_paths.contains_key(&handle)
    } || kobj::with(|k| matches!(k.get(me, handle), Some(Object::File { .. })));
    if file { ERROR_INVALID_PARAMETER } else { ERROR_INVALID_HANDLE }
}

#[cfg(test)]
#[path = "not_pipe_tests.rs"]
mod tests;
