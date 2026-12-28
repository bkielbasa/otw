//! WSAAsyncGetServByName and WSAAsyncGetServByPort (#2265), as `ws2265.c
//! srv-*` saw them on Windows Server 2025 and 2022:
//!
//! - The call gives a task's value, another each time, and leaves the last
//!   error; the answer comes as the message asked for, its wParam the
//!   task, its lParam's low word the bytes the answer needs and its high
//!   word the error.
//! - The buffer: the SERVENT (32 bytes in a 64-bit process, 16 in a 32-bit
//!   one), the list of the aliases' pointers and its NULL, the name, the
//!   protocol, then the aliases. The name is the service's own, however
//!   the program wrote it; no protocol is any.
//! - Too small a buffer (or none of it): WSAENOBUFS, the bytes needed in
//!   the low word. No such service with that protocol: WSANO_DATA, 0.
//!
//! The answer is made in the call (OTW's services are a table), the
//! message posted before it returns. No name, or no buffer where the
//! length says there is one, ends the process on Windows; here they are
//! an unknown service and WSAENOBUFS.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WSANO_DATA: u32 = 11004;

/// The last task's value.
#[derive(Default)]
struct Tasks(u32);

/// A service's other names, those measured: OTW has none for the rest.
fn aliases(name: &str) -> &'static [&'static str] {
    match name {
        "http" => &["www", "www-http"],
        "smtp" => &["mail"],
        _ => &[],
    }
}

/// The SERVENT of a service as it lies at `at`, what it points at after it.
fn servent(at: u64, size: usize, name: &str, protocol: &str, port: u16) -> Vec<u8> {
    let aliases = aliases(name);
    let list = 4 * size;
    let name_at = list + (aliases.len() + 1) * size;
    let protocol_at = name_at + name.len() + 1;
    let mut bytes = vec![0u8; name_at];
    let pointer = |bytes: &mut [u8], place: usize, to: usize| bytes[place..place + size].copy_from_slice(&(at + to as u64).to_le_bytes()[..size]);
    pointer(&mut bytes, 0, name_at);
    pointer(&mut bytes, size, list);
    // (In a 64-bit process s_proto comes before s_port.)
    let (port_place, protocol_place) = if size == 8 { (3 * size, 2 * size) } else { (2 * size, 3 * size) };
    pointer(&mut bytes, protocol_place, protocol_at);
    bytes[port_place..port_place + 2].copy_from_slice(&port.to_be_bytes());
    let mut alias_at = protocol_at + protocol.len() + 1;
    for (index, alias) in aliases.iter().enumerate() {
        pointer(&mut bytes, list + index * size, alias_at);
        alias_at += alias.len() + 1;
    }
    for text in [name, protocol].iter().chain(aliases) {
        bytes.extend(text.as_bytes());
        bytes.push(0);
    }
    bytes
}

/// WSAAsyncGetServByName(window, message, name, protocol, buffer, length)
/// or WSAAsyncGetServByPort(window, message, port, protocol, buffer,
/// length); `None` for another call.
pub(super) fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    if !matches!(name, "WSAAsyncGetServByName" | "WSAAsyncGetServByPort") {
        return None;
    }
    if !started(ctx) {
        set_last_error(ctx, WSANOTINITIALISED);
        return Some(ApiOutcome::new(0, count));
    }
    // (The texts and the buffer whole: a 64-bit program's may be above
    // 4 GiB.)
    let (protocol_at, buffer) = (whole_arg(ctx, args, 3), whole_arg(ctx, args, 4));
    let protocol = read_cstr_limited(memory, protocol_at, 16);
    let found = if name == "WSAAsyncGetServByName" {
        let wanted = read_cstr_limited(memory, whole_arg(ctx, args, 2), 32);
        service_port(&wanted, &protocol).and_then(|(port, protocol)| service_name(port, protocol.as_bytes()).map(|(name, protocol)| (name, protocol, port)))
    } else {
        let port = (args[2] as u16).swap_bytes();
        service_name(port, &protocol).map(|(name, protocol)| (name, protocol, port))
    };
    let (length, error) = match found {
        None => (0, WSANO_DATA),
        Some((name, protocol, port)) => {
            let bytes = servent(buffer, memory.ptr_size() as usize, name, protocol, port);
            let fits = buffer != 0 && args[5] as usize >= bytes.len() && memory.write_bytes_at(buffer, &bytes).is_some();
            (bytes.len() as u32, if fits { 0 } else { WSAENOBUFS })
        }
    };
    let task = {
        let mut shared = ctx.shared.borrow_mut();
        let tasks = shared.ext.get_mut::<Tasks>();
        tasks.0 = tasks.0 % 0xffff + 1;
        tasks.0
    };
    if args[0] != 0 {
        crate::win32::user::post(ctx, args[0], args[1], task, error << 16 | length);
    }
    Some(ApiOutcome::new(task, count))
}

/// The process ends (`Dll::reset_for_process`).
pub(super) fn reset(shared: &mut SharedState) {
    shared.ext.reset::<Tasks>();
}

#[cfg(test)]
#[path = "async_service_tests.rs"]
mod tests;
