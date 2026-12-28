//! ImpersonateNamedPipeClient (#2210): the calling thread acts as the
//! client of a pipe's server end. The MSYS2 runtime's pty master asks it of
//! its control pipe before it looks at the request: without it the thread
//! never took the request to end, and mintty's window stayed after bash's
//! `exit`. As measured (`scripts/windows-oracle/pipeimp2210.c`,
//! `testdata/pipeimp2210-windows.txt`; Server 2025 and 2022, x64 and x86
//! alike):
//!
//! - A client opened without SECURITY_SQOS_PRESENT is known once
//!   something of it was read (part of it, or peeked at): until then
//!   ERROR_CANNOT_IMPERSONATE. The thread's token is then an impersonation
//!   token of level SecurityImpersonation. One opened with it is known from
//!   the start, at the level it gave.
//! - It stays known after the client closed, until DisconnectNamedPipe;
//!   no client yet, or a new one not read yet, ERROR_CANNOT_IMPERSONATE.
//! - An anonymous pipe's read end is a server end. The other end of a
//!   pipe is ERROR_INVALID_FUNCTION, as is a file; what is no file
//!   ERROR_INVALID_HANDLE. The last error is left alone when it is TRUE.
//!
//! The client is who opened the pipe: a client that impersonates another
//! between its open and its write (SECURITY_CONTEXT_TRACKING) is not
//! looked at.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::kobj::Pipe;
use crate::win32::security::handles;
use crate::win32::security::token::{Token, SECURITY_IMPERSONATION};

const ERROR_INVALID_FUNCTION: u32 = 1;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_CANNOT_IMPERSONATE: u32 = 1368;
const FSCTL_PIPE_IMPERSONATE: u32 = 0x11_001C;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_DEVICE_REQUEST: u32 = 0xC000_0010;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const STATUS_ILLEGAL_FUNCTION: u32 = 0xC000_00AF;
const STATUS_CANNOT_IMPERSONATE: u32 = 0xC000_010D;
/// CreateFile's flags: the client says how it may be impersonated, and
/// the SECURITY_IMPERSONATION_LEVEL's place in them.
const SECURITY_SQOS_PRESENT: u32 = 0x10_0000;
const LEVEL_SHIFT: u32 = 16;

/// A pipe's client as its server may act: who opened it, at which level,
/// and whether the server knows it yet.
#[derive(Debug, Clone, Default)]
pub struct Client {
    token: Option<Box<Token>>,
    level: u32,
    known: bool,
}

/// The client a CreateFile with `flags` by the calling thread makes.
pub(super) fn client(ctx: &ApiContext, flags: u32) -> Client {
    let given = flags & SECURITY_SQOS_PRESENT != 0;
    let level = if given { flags >> LEVEL_SHIFT & 3 } else { SECURITY_IMPERSONATION };
    Client { token: Some(Box::new(handles::effective(ctx))), level, known: given }
}

/// The server end read (or peeked at) something of `p`'s client.
pub(super) fn read(p: &mut Pipe, side: usize) {
    if side == 0 {
        p.client.known = true;
    }
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    (name == "ImpersonateNamedPipeClient").then_some(1)
}

pub(super) fn call(ctx: &ApiContext, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let done = match impersonate(ctx, a.first().copied().unwrap_or(0) as u32) {
        Ok(()) => 1,
        Err(code) => {
            set_error(ctx, code);
            0
        }
    };
    Some(ApiOutcome::wide(done, count))
}

/// The client the server end `side` of `pipe` may act as: its token and
/// level.
fn client_of(ctx: &ApiContext, (pipe, side): (u64, usize)) -> Result<(Token, u32), u32> {
    if side != 0 {
        return Err(ERROR_INVALID_FUNCTION);
    }
    let client = kobj::with(|k| k.pipes.get(&pipe).filter(|p| p.connected && p.client.known).map(|p| p.client.clone()));
    let Some(client) = client else { return Err(ERROR_CANNOT_IMPERSONATE) };
    // (CreatePipe notes no client: both ends are the maker's.)
    let level = if client.token.is_some() { client.level } else { SECURITY_IMPERSONATION };
    Ok((client.token.map_or_else(|| ctx.shared.borrow().token.clone(), |token| *token), level))
}

/// The client's user name, which GetNamedPipeHandleState gives the server
/// (`pipe2495.c err`, #2495: refused as ImpersonateNamedPipeClient is, by
/// the client's end too), into the `room` characters at `at`. (Too few:
/// not measured, GetUserName's error.) Not asked for (`at` 0): Ok.
pub(super) fn user_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, end: (u64, usize), (at, room): (u64, u32), wide: bool) -> Result<(), u32> {
    if at == 0 {
        return Ok(());
    }
    let name = client_of(ctx, end)?.0.user.name;
    let bytes: Vec<u8> = if wide {
        name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    } else {
        crate::win32::unicode::string_to_cp(&name).into_iter().chain([0]).collect()
    };
    if bytes.len() > room as usize * if wide { 2 } else { 1 } {
        return Err(ERROR_INSUFFICIENT_BUFFER);
    }
    let _ = memory.write_bytes_at(at, &bytes);
    Ok(())
}

fn impersonate(ctx: &ApiContext, handle: u32) -> Result<(), u32> {
    let Some(end) = pipe_end(ctx, handle) else { return Err(not_pipe::error_of(ctx, handle, not_pipe::Ask::Control)) };
    let (mut token, level) = client_of(ctx, end)?;
    token.limits.impersonation = Some(level);
    let (pid, thread) = {
        let shared = ctx.shared.borrow();
        (shared.pid, shared.current_thread)
    };
    handles::set_thread_token(pid, thread, Some(token));
    Ok(())
}

/// NtFsControlFile (handle, event, apc, its context, &IO_STATUS_BLOCK,
/// code, ...) of FSCTL_PIPE_IMPERSONATE, which the MSYS2 runtime calls in
/// ImpersonateNamedPipeClient's stead (None: another code). A pipe end's
/// status is in the block too, and the event is set, whatever it is;
/// another handle's leaves both alone.
pub fn fs_control(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Option<u32> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    if arg(5) as u32 != FSCTL_PIPE_IMPERSONATE {
        return None;
    }
    let handle = arg(0) as u32;
    let result = impersonate(ctx, handle);
    if pipe_end(ctx, handle).is_none() {
        return Some(if crate::win32::no_handle::is_no_handle(ctx, handle) {
            STATUS_INVALID_HANDLE
        } else if result == Err(ERROR_INVALID_FUNCTION) {
            STATUS_INVALID_DEVICE_REQUEST
        } else {
            STATUS_OBJECT_TYPE_MISMATCH
        });
    }
    let status = match result {
        Ok(()) => STATUS_SUCCESS as u32,
        Err(ERROR_INVALID_FUNCTION) => STATUS_ILLEGAL_FUNCTION,
        Err(_) => STATUS_CANNOT_IMPERSONATE,
    };
    if arg(4) != 0 {
        crate::win32::ntfile::query::write_io_status_at(memory, arg(4), status, 0);
    }
    if arg(1) != 0 {
        let _ = crate::win32::ntnative::kernel(ctx, memory, "SetEvent", &[arg(1) as u32]);
    }
    Some(status)
}

#[cfg(test)]
#[path = "impersonate_tests.rs"]
mod tests;
