//! getsockopt(SOL_SOCKET, SO_BSP_STATE): a socket's CSADDR_INFO (#2265),
//! as `ws2265.c bsp-*` saw it on Windows Server 2025 and 2022.
//!
//! - The structure (40 bytes in a 64-bit process, 24 in a 32-bit one: two
//!   SOCKET_ADDRESSes, the socket's type and its protocol), then the local
//!   and the remote SOCKADDR_IN it points at, 16 bytes each. An address
//!   the socket has not is a NULL pointer with the length 0: both of a
//!   fresh socket, the remote one of a bound or listening one.
//! - The local address of a stream socket that connected without a bind is
//!   0.0.0.0 with its port, not the address getsockname gives.
//! - A buffer without room for both addresses is WSAEFAULT, buffer and
//!   length untouched (measured of a connected socket; here of every one).
//!   The length is left as given on success too.
//!
//! Until #2265 the option read as a DWORD of 0 with success, as every
//! option OTW does not know: a 64-bit program followed the NULL pointer
//! to the address its connected socket must have.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const SO_BSP_STATE: u32 = 0x1009;
const NAME: usize = 16;

/// getsockopt(`socket`, SOL_SOCKET, SO_BSP_STATE) into the buffer at `at`,
/// its length at `length_at` (both whole).
pub(super) fn get(shared: &mut SharedState, memory: &mut dyn GuestMemory, socket: u32, at: u64, length_at: u64, count: usize) -> ApiOutcome {
    let state = shared.ext.get_mut::<WinSockState>();
    let Some(entry) = state.sockets.get(&socket) else {
        return fail(state, WSAENOTSOCK, count);
    };
    let datagram = matches!(entry.kind, GuestSocket::Udp(_) | GuestSocket::Unbound { kind: SOCK_DGRAM, .. });
    let local = entry.local_addr.map(|name| if entry.never_bound { SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, name.port()) } else { name });
    let info = csaddr_info(at, memory.ptr_size() as usize, local, entry.remote_addr, datagram);
    let room = if length_at == 0 { 0 } else { memory.read_u32_at(length_at).unwrap_or(0) as usize };
    let written = at != 0 && room >= info.len() && memory.write_bytes_at(at, &info).is_some();
    let state = shared.ext.get_mut::<WinSockState>();
    if written {
        ok(state, 0, count)
    } else {
        fail(state, WSAEFAULT, count)
    }
}

/// The CSADDR_INFO as it lies at `at`, the two addresses after it.
fn csaddr_info(at: u64, size: usize, local: Option<SocketAddrV4>, remote: Option<SocketAddrV4>, datagram: bool) -> Vec<u8> {
    // (A SOCKET_ADDRESS is a pointer and an int, padded to the pointer.)
    let header = 4 * size + 8;
    let mut bytes = vec![0u8; header + 2 * NAME];
    for (index, name) in [local, remote].into_iter().enumerate() {
        let Some(name) = name else { continue };
        let (entry, place) = (index * 2 * size, header + index * NAME);
        bytes[entry..entry + size].copy_from_slice(&(at + place as u64).to_le_bytes()[..size]);
        bytes[entry + size..entry + size + 4].copy_from_slice(&(NAME as u32).to_le_bytes());
        bytes[place..place + 2].copy_from_slice(&AF_INET.to_le_bytes());
        bytes[place + 2..place + 4].copy_from_slice(&name.port().to_be_bytes());
        bytes[place + 4..place + 8].copy_from_slice(&name.ip().octets());
    }
    let (kind, protocol) = if datagram { (SOCK_DGRAM, 17u32) } else { (SOCK_STREAM, 6) };
    bytes[4 * size..4 * size + 4].copy_from_slice(&kind.to_le_bytes());
    bytes[4 * size + 4..header].copy_from_slice(&protocol.to_le_bytes());
    bytes
}

#[cfg(test)]
#[path = "bsp_state_tests.rs"]
mod tests;
