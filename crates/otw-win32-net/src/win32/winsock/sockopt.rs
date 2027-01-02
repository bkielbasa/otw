//! `getsockopt` and `setsockopt` for IPv4 TCP and UDP sockets (#2610), as
//! `scripts/windows-oracle/sockopt2610.c` measured them on Windows Server
//! 2025 and 2022, 32-bit and 64-bit alike.
//!
//! - The socket handle is checked first (`WSAENOTSOCK`), before `optval`,
//!   `optlen`, `level` or `optname`.
//! - `getsockopt` checks `optval == NULL`, `optlen == NULL` and
//!   `*optlen <= 0` next (`WSAEFAULT`, `*optlen` and `optval` untouched).
//! - Options answered in user-mode `msafd.dll` (`SOL_SOCKET`'s classic
//!   options: `SO_SNDTIMEO`, `SO_RCVTIMEO`, `SO_SNDBUF`, `SO_RCVBUF`,
//!   `SO_LINGER`, `SO_DONTLINGER`, `SO_ERROR`, `SO_TYPE`, `SO_ACCEPTCONN`,
//!   `SO_KEEPALIVE` on UDP, `SO_BROADCAST`, `SO_OOBINLINE`, `SO_GROUP_ID`,
//!   `SO_GROUP_PRIORITY`, `SO_MAX_MSG_SIZE`, `SO_CONDITIONAL_ACCEPT`,
//!   `SO_PROTOCOL_INFOA`/`W`) leave `*optlen` untouched when they fail
//!   (`SO_PROTOCOL_INFOA` writes `372`).
//! - Options forwarded to `tcpip.sys` (all other `SOL_SOCKET` options,
//!   `IPPROTO_TCP`, `IPPROTO_IP`, `IPPROTO_IPV6`, `IPPROTO_UDP`, and
//!   unknown levels) set `*optlen = 0` when they fail:
//!   - TCP fails unknown options on `SOL_SOCKET`, `IPPROTO_TCP`,
//!     `IPPROTO_IP` and `IPPROTO_IPV6` with `WSAENOPROTOOPT` (10042), and
//!     other levels (`IPPROTO_UDP`, `IPPROTO_ICMP`, `0x7FFF`, `-1`, ...)
//!     with `WSAEINVAL` (10022).
//!   - UDP fails unknown options on `IPPROTO_IP` and `IPPROTO_IPV6` with
//!     `WSAENOPROTOOPT` (10042), and unknown `SOL_SOCKET` or `IPPROTO_UDP`
//!     options, `IPPROTO_TCP`, and other levels with `WSAEINVAL` (10022).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::Duration;

use super::*;

const WSAENOPROTOOPT: u32 = 10042;
const SOL_SOCKET: u32 = 0xFFFF;
const IPPROTO_IP: u32 = 0;
const IPPROTO_TCP: u32 = 6;
const IPPROTO_UDP: u32 = 17;
const IPPROTO_IPV6: u32 = 41;

const SO_DEBUG: u32 = 0x0001;
const SO_ACCEPTCONN: u32 = 0x0002;
const SO_KEEPALIVE: u32 = 0x0008;
const SO_DONTROUTE: u32 = 0x0010;
const SO_BROADCAST: u32 = 0x0020;
const SO_OOBINLINE: u32 = 0x0100;
const SO_SNDBUF: u32 = 0x1001;
const SO_RCVBUF: u32 = 0x1002;
const SO_SNDTIMEO: u32 = 0x1005;
const SO_ERROR: u32 = 0x1007;
const SO_GROUP_ID: u32 = 0x2001;
const SO_GROUP_PRIORITY: u32 = 0x2002;
const SO_MAX_MSG_SIZE: u32 = 0x2003;
const SO_PROTOCOL_INFOA: u32 = 0x2004;
const SO_PROTOCOL_INFOW: u32 = 0x2005;
const SO_CONDITIONAL_ACCEPT: u32 = 0x3002;
const SO_PAUSE_ACCEPT: u32 = 0x3003;
const SO_RANDOMIZE_PORT: u32 = 0x3005;
const SO_PORT_SCALABILITY: u32 = 0x3006;
const SO_REUSE_UNICASTPORT: u32 = 0x3007;
const SO_CONNECT_TIME: u32 = 0x700C;

const DEFAULT_BUF: u32 = 131_072;
const UDP4_MAX_MSG: u32 = 65_507;

/// Per-socket options kept for `getsockopt` readback.
#[derive(Clone, Debug)]
pub(super) struct Options {
    debug: bool,
    keepalive: bool,
    dontroute: bool,
    broadcast: bool,
    oobinline: bool,
    conditional_accept: bool,
    pause_accept: bool,
    randomize_port: bool,
    port_scalability: bool,
    reuse_unicastport: bool,
    sndbuf: u32,
    rcvbuf: u32,
    nodelay: bool,
    tcp_expedited: bool,
    tcp_stdurg: bool,
    tcp_nourg: bool,
    tcp_nosynretries: bool,
    tcp_timestamps: bool,
    tcp_delay_fin_ack: bool,
    tcp_fastopen: bool,
    tcp_fail_icmp: bool,
    keepidle: u32,
    maxrt: u32,
    maxrtms: u32,
    keepcnt: u32,
    keepintvl: u32,
    ttl: u32,
    multicast_if: u32,
    multicast_ttl: u32,
    multicast_loop: bool,
    hoplimit: bool,
    recverr: bool,
    protection_level: u32,
    unicast_if: u32,
    user_mtu: u32,
    v6_hops: u32,
    v6_dontfrag: bool,
    v6_only: bool,
    v6_multicast_if: u32,
    v6_multicast_hops: u32,
    v6_multicast_loop: bool,
    v6_hoplimit: bool,
    v6_unicast_if: u32,
    v6_recverr: bool,
    v6_user_mtu: u32,
    udp_nochecksum: bool,
    udp_send_msg_size: u32,
    udp_coalesced_size: u32,
}

impl Options {
    pub(super) fn new(tcp: bool) -> Self {
        Self {
            debug: false,
            keepalive: false,
            dontroute: false,
            broadcast: false,
            oobinline: false,
            conditional_accept: false,
            pause_accept: false,
            randomize_port: false,
            port_scalability: false,
            reuse_unicastport: false,
            sndbuf: DEFAULT_BUF,
            rcvbuf: DEFAULT_BUF,
            nodelay: false,
            tcp_expedited: false,
            tcp_stdurg: false,
            tcp_nourg: false,
            tcp_nosynretries: false,
            tcp_timestamps: false,
            tcp_delay_fin_ack: false,
            tcp_fastopen: false,
            tcp_fail_icmp: false,
            keepidle: 7200,
            maxrt: 0,
            maxrtms: 0,
            keepcnt: 10,
            keepintvl: 1,
            ttl: 128,
            multicast_if: 0,
            multicast_ttl: 1,
            multicast_loop: true,
            hoplimit: false,
            recverr: false,
            protection_level: 10,
            unicast_if: 0,
            user_mtu: u32::MAX,
            v6_hops: 128,
            v6_dontfrag: tcp,
            v6_only: true,
            v6_multicast_if: 0,
            v6_multicast_hops: 1,
            v6_multicast_loop: true,
            v6_hoplimit: false,
            v6_unicast_if: 0,
            v6_recverr: false,
            v6_user_mtu: u32::MAX,
            udp_nochecksum: false,
            udp_send_msg_size: 0,
            udp_coalesced_size: 0,
        }
    }
}

/// How a successful `getsockopt` writes its value, or how it fails.
enum Answer {
    /// Zero bytes written, `*optlen = 0` (`IP_OPTIONS`, `IPV6_HOPOPTS`).
    Empty,
    /// One byte written, `*optlen = 1`.
    Byte(u8),
    /// `min(room, 4)` bytes of a `u32` written, `*optlen = min(room, 4)`.
    Flex(u32),
    /// 4-byte `DWORD` in `msafd.dll` (`room < 4`: `WSAEFAULT`, `*optlen` left).
    MsafdDword(u32),
    /// 4-byte `DWORD` in `tcpip.sys` (`room < 4`: `WSAEFAULT`, `*optlen = 0`).
    TcpipDword(u32),
    /// Error in `msafd.dll` (`*optlen` left untouched).
    MsafdErr(u32),
    /// Error in `tcpip.sys` (`*optlen = 0`).
    TcpipErr(u32),
}

fn is_udp(entry: &SocketEntry) -> bool {
    matches!(entry.kind, GuestSocket::Udp(_) | GuestSocket::Unbound { kind: SOCK_DGRAM, .. })
}

/// `setsockopt(socket, level, option, value_at, optlen)`.
pub(super) fn set(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    socket: u32,
    level: u32,
    option: u32,
    value_at: u64,
    optlen: u32,
    count: usize,
) -> ApiOutcome {
    let Some(entry) = shared.ext.get_mut::<WinSockState>().sockets.get(&socket) else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    };
    let udp = is_udp(entry);

    // SO_REUSEADDR and SO_EXCLUSIVEADDRUSE (#1575): up to 4 bytes, optlen 0
    // is a no-op when value_at is non-NULL; NULL with nonzero length faults.
    if level == SOL_SOCKET && matches!(option, binds::SO_REUSEADDR | binds::SO_EXCLUSIVEADDRUSE) {
        if value_at == 0 && optlen != 0 {
            return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
        }
        let bytes = memory.read_bytes_at(value_at, optlen.min(4) as usize).unwrap_or_default();
        if bytes.is_empty() {
            return ok(shared.ext.get_mut::<WinSockState>(), 0, count);
        }
        let on = bytes.iter().any(|&b| b != 0);
        let entry = shared.ext.get_mut::<WinSockState>().entry(socket).unwrap();
        return match binds::set_option(entry.reuse, option, on) {
            Ok(reuse) => {
                entry.reuse = reuse;
                ok(shared.ext.get_mut::<WinSockState>(), 0, count)
            }
            Err(code) => fail(shared.ext.get_mut::<WinSockState>(), code, count),
        };
    }

    if value_at == 0 && optlen != 0 {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
    }

    // SO_LINGER and SO_DONTLINGER (#1649): stream-only; UDP rejects with WSAENOPROTOOPT.
    if level == SOL_SOCKET && matches!(option, stream_end::SO_LINGER | stream_end::SO_DONTLINGER) {
        if udp {
            return fail(shared.ext.get_mut::<WinSockState>(), WSAENOPROTOOPT, count);
        }
        let entry = shared.ext.get_mut::<WinSockState>().entry(socket).unwrap();
        if optlen < 4 || value_at == 0 {
            return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
        }
        if let Some(res) = stream_end::set_option(entry, memory, option, value_at, optlen) {
            return match res {
                Ok(()) => ok(shared.ext.get_mut::<WinSockState>(), 0, count),
                Err(code) => fail(shared.ext.get_mut::<WinSockState>(), code, count),
            };
        }
    }

    let read_u8 = |memory: &mut dyn GuestMemory| -> Result<u8, u32> {
        if value_at == 0 || optlen < 1 {
            return Err(WSAEFAULT);
        }
        memory.read_bytes_at(value_at, 1).and_then(|b| b.first().copied()).ok_or(WSAEFAULT)
    };
    let read_bool1 = |memory: &mut dyn GuestMemory| -> Result<bool, u32> {
        if value_at == 0 || optlen < 1 {
            return Err(WSAEFAULT);
        }
        let bytes = memory.read_bytes_at(value_at, optlen.min(4) as usize).ok_or(WSAEFAULT)?;
        Ok(bytes.iter().any(|&b| b != 0))
    };
    let read_u32 = |memory: &mut dyn GuestMemory| -> Result<u32, u32> {
        if value_at == 0 || optlen < 4 {
            return Err(WSAEFAULT);
        }
        memory.read_u32_at(value_at).ok_or(WSAEFAULT)
    };

    // IP_PKTINFO and control-message options (#1550).
    if cmsg::is_known(level, option) {
        if !udp && matches!(option, 19 | 40 | 50) {
            return fail(shared.ext.get_mut::<WinSockState>(), WSAEINVAL, count);
        }
        if value_at == 0 || optlen < 1 {
            return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
        }
        let Some(bytes) = memory.read_bytes_at(value_at, optlen.min(4) as usize) else {
            return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
        };
        let entry = shared.ext.get_mut::<WinSockState>().entry(socket).unwrap();
        if let Some(res) = cmsg::set_option(&mut entry.control, udp, level, option, &bytes) {
            return match res {
                Ok(()) => ok(shared.ext.get_mut::<WinSockState>(), 0, count),
                Err(code) => fail(shared.ext.get_mut::<WinSockState>(), code, count),
            };
        }
    }

    let result: Result<(), u32> = match (level, option) {
        (SOL_SOCKET, SO_DEBUG) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.debug = v != 0;
        }),
        (SOL_SOCKET, SO_KEEPALIVE) if !udp => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.keepalive = on;
        }),
        (SOL_SOCKET, SO_KEEPALIVE) => Err(WSAENOPROTOOPT),
        (SOL_SOCKET, SO_DONTROUTE) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.dontroute = on;
        }),
        (SOL_SOCKET, SO_BROADCAST) if udp => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.broadcast = v != 0;
        }),
        (SOL_SOCKET, SO_BROADCAST) => Err(WSAENOPROTOOPT),
        (SOL_SOCKET, SO_OOBINLINE) if !udp => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.oobinline = v != 0;
        }),
        (SOL_SOCKET, SO_OOBINLINE) => Err(WSAENOPROTOOPT),
        (SOL_SOCKET, SO_SNDBUF) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.sndbuf = v;
        }),
        (SOL_SOCKET, SO_RCVBUF) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.rcvbuf = v;
        }),
        (SOL_SOCKET, SO_RCVTIMEO) => read_u32(memory).map(|ms| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().receive_timeout =
                (ms != 0).then(|| Duration::from_millis(u64::from(ms)));
        }),
        (SOL_SOCKET, SO_SNDTIMEO) => read_u32(memory).map(|ms| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().unsent.timeout =
                (ms != 0).then(|| Duration::from_millis(u64::from(ms)));
        }),
        (SOL_SOCKET, SO_ERROR) => read_u32(memory).map(|_| {}),
        (SOL_SOCKET, SO_CONDITIONAL_ACCEPT) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.conditional_accept = v != 0;
        }),
        (SOL_SOCKET, SO_PAUSE_ACCEPT) if !udp => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.pause_accept = on;
        }),
        (SOL_SOCKET, SO_RANDOMIZE_PORT) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.randomize_port = on;
        }),
        (SOL_SOCKET, SO_PORT_SCALABILITY) if !udp => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.port_scalability = on;
        }),
        (SOL_SOCKET, SO_REUSE_UNICASTPORT) if !udp => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.reuse_unicastport = on;
        }),
        (SOL_SOCKET, SO_ACCEPTCONN | SO_TYPE | SO_GROUP_PRIORITY) => Err(WSAENOPROTOOPT),
        (SOL_SOCKET, bsp_state::SO_BSP_STATE | SO_CONNECT_TIME | SO_PROTOCOL_INFOA | SO_PROTOCOL_INFOW) => {
            Err(WSAENOPROTOOPT)
        }
        (SOL_SOCKET, SO_MAX_MSG_SIZE) => Err(if udp { WSAEINVAL } else { WSAENOPROTOOPT }),
        (SOL_SOCKET, _) => Err(if udp { WSAEINVAL } else { WSAENOPROTOOPT }),

        (IPPROTO_TCP, _) if udp => Err(WSAEINVAL),
        (IPPROTO_TCP, 1) => read_bool1(memory).map(|on| {
            let entry = shared.ext.get_mut::<WinSockState>().entry(socket).unwrap();
            entry.options.nodelay = on;
            if let GuestSocket::TcpStream(stream) = &entry.kind {
                let _ = stream.set_nodelay(on);
            }
        }),
        (IPPROTO_TCP, 2) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.tcp_expedited = on;
        }),
        (IPPROTO_TCP, 3) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.keepidle = v;
        }),
        (IPPROTO_TCP, 5) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.maxrt = v;
        }),
        (IPPROTO_TCP, 6) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.tcp_stdurg = on;
        }),
        (IPPROTO_TCP, 7) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.tcp_nourg = on;
        }),
        (IPPROTO_TCP, 9) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.tcp_nosynretries = on;
        }),
        (IPPROTO_TCP, 10) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.tcp_timestamps = on;
        }),
        (IPPROTO_TCP, 13) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.tcp_delay_fin_ack = on;
        }),
        (IPPROTO_TCP, 14) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.maxrtms = v;
        }),
        (IPPROTO_TCP, 15) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.tcp_fastopen = on;
        }),
        (IPPROTO_TCP, 16) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.keepcnt = v;
        }),
        (IPPROTO_TCP, 17) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.keepintvl = v;
        }),
        (IPPROTO_TCP, 18) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.tcp_fail_icmp = on;
        }),
        (IPPROTO_TCP, _) => Err(WSAENOPROTOOPT),

        (IPPROTO_IP, 4) => {
            let v = if optlen >= 4 { read_u32(memory) } else { read_u8(memory).map(u32::from) };
            v.and_then(|ttl| {
                if ttl > 255 {
                    Err(WSAEINVAL)
                } else {
                    shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.ttl = ttl;
                    Ok(())
                }
            })
        }
        (IPPROTO_IP, 9) if udp => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.multicast_if = v;
        }),
        (IPPROTO_IP, 10) if udp => {
            let v = if optlen >= 4 { read_u32(memory) } else { read_u8(memory).map(u32::from) };
            v.and_then(|ttl| {
                if ttl > 255 {
                    Err(WSAEINVAL)
                } else {
                    shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.multicast_ttl = ttl;
                    Ok(())
                }
            })
        }
        (IPPROTO_IP, 11) if udp => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.multicast_loop = on;
        }),
        (IPPROTO_IP, 12 | 13) if udp => {
            if value_at == 0 || optlen < 8 { Err(WSAEFAULT) } else { Ok(()) }
        }
        (IPPROTO_IP, 21) if udp => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.hoplimit = v != 0;
        }),
        (IPPROTO_IP, 23) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.protection_level = v;
        }),
        (IPPROTO_IP, 31) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.unicast_if = v;
        }),
        (IPPROTO_IP, 75) if udp => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.recverr = v != 0;
        }),
        (IPPROTO_IP, 76) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.user_mtu = v;
        }),
        (IPPROTO_IP, 2 | 9 | 10 | 11 | 21 | 47 | 51 | 75) => Err(WSAEINVAL),
        (IPPROTO_IP, _) => Err(WSAENOPROTOOPT),

        (IPPROTO_IPV6, 4) => {
            let v = if optlen >= 4 { read_u32(memory) } else { read_u8(memory).map(u32::from) };
            v.and_then(|hops| {
                if hops > 255 {
                    Err(WSAEINVAL)
                } else {
                    shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.v6_hops = hops;
                    Ok(())
                }
            })
        }
        (IPPROTO_IPV6, 9) if udp => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.v6_multicast_if = v;
        }),
        (IPPROTO_IPV6, 10) if udp => {
            let v = if optlen >= 4 { read_u32(memory) } else { read_u8(memory).map(u32::from) };
            v.and_then(|hops| {
                if hops > 255 {
                    Err(WSAEINVAL)
                } else {
                    shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.v6_multicast_hops = hops;
                    Ok(())
                }
            })
        }
        (IPPROTO_IPV6, 11) if udp => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.v6_multicast_loop = on;
        }),
        (IPPROTO_IPV6, 14) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.v6_dontfrag = on;
        }),
        (IPPROTO_IPV6, 21) if udp => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.v6_hoplimit = v != 0;
        }),
        (IPPROTO_IPV6, 23) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.protection_level = v;
        }),
        (IPPROTO_IPV6, 27) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.v6_only = on;
        }),
        (IPPROTO_IPV6, 31) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.v6_unicast_if = v;
        }),
        (IPPROTO_IPV6, 75) if udp => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.v6_recverr = v != 0;
        }),
        (IPPROTO_IPV6, 76) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.v6_user_mtu = v;
        }),
        (IPPROTO_IPV6, 2 | 9 | 10 | 11 | 21 | 75) => Err(WSAEINVAL),
        (IPPROTO_IPV6, _) => Err(WSAENOPROTOOPT),

        (IPPROTO_UDP, _) if !udp => Err(WSAEINVAL),
        (IPPROTO_UDP, 1) => read_bool1(memory).map(|on| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.udp_nochecksum = on;
        }),
        (IPPROTO_UDP, 2) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.udp_send_msg_size = v;
        }),
        (IPPROTO_UDP, 3) => read_u32(memory).map(|v| {
            shared.ext.get_mut::<WinSockState>().entry(socket).unwrap().options.udp_coalesced_size = v;
        }),
        (IPPROTO_UDP, _) => Err(WSAEINVAL),

        _ => Err(WSAEINVAL),
    };

    match result {
        Ok(()) => ok(shared.ext.get_mut::<WinSockState>(), 0, count),
        Err(code) => fail(shared.ext.get_mut::<WinSockState>(), code, count),
    }
}

/// `getsockopt(socket, level, option, value_at, length_at)`.
pub(super) fn get(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    socket: u32,
    level: u32,
    option: u32,
    value_at: u64,
    length_at: u64,
    count: usize,
) -> ApiOutcome {
    if !shared.ext.get_mut::<WinSockState>().sockets.contains_key(&socket) {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAENOTSOCK, count);
    }
    if level == SOL_SOCKET && option == bsp_state::SO_BSP_STATE {
        return bsp_state::get(shared, memory, socket, value_at, length_at, count);
    }
    if length_at == 0 {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
    }
    let Some(room) = memory.read_u32_at(length_at) else {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
    };
    if value_at == 0 || (room as i32) <= 0 {
        return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
    }

    let entry = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&socket).unwrap();
    let udp = is_udp(entry);

    if level == SOL_SOCKET && matches!(option, SO_PROTOCOL_INFOA | SO_PROTOCOL_INFOW) {
        let wide = option == SO_PROTOCOL_INFOW;
        let info = crate::win32::ws2::PROVIDERS[usize::from(udp)].info(wide);
        let needed = info.len() as u32;
        if room < needed {
            if !wide {
                let _ = memory.write_u32_at(length_at, needed);
            }
            return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
        }
        let _ = memory.write_bytes_at(value_at, &info);
        let _ = memory.write_u32_at(length_at, needed);
        return ok(shared.ext.get_mut::<WinSockState>(), 0, count);
    }

    let answer = match (level, option) {
        (SOL_SOCKET, SO_DEBUG) => Answer::Flex(u32::from(entry.options.debug)),
        (SOL_SOCKET, SO_ACCEPTCONN) if !udp => Answer::Flex(u32::from(entry.listens_tcp)),
        (SOL_SOCKET, SO_ACCEPTCONN) => Answer::MsafdErr(WSAENOPROTOOPT),
        (SOL_SOCKET, binds::SO_REUSEADDR | binds::SO_EXCLUSIVEADDRUSE) => {
            Answer::Flex(binds::get_option(entry.reuse, option))
        }
        (SOL_SOCKET, SO_KEEPALIVE) if !udp => Answer::Byte(u8::from(entry.options.keepalive)),
        (SOL_SOCKET, SO_KEEPALIVE) => Answer::MsafdErr(WSAENOPROTOOPT),
        (SOL_SOCKET, SO_DONTROUTE) => Answer::Byte(u8::from(entry.options.dontroute)),
        (SOL_SOCKET, SO_BROADCAST) if udp => Answer::Flex(u32::from(entry.options.broadcast)),
        (SOL_SOCKET, SO_BROADCAST) => Answer::MsafdErr(WSAENOPROTOOPT),
        (SOL_SOCKET, stream_end::SO_LINGER) if !udp => {
            Answer::MsafdDword(stream_end::get_option(entry, option).unwrap_or(0))
        }
        (SOL_SOCKET, stream_end::SO_DONTLINGER) if !udp => {
            Answer::Flex(stream_end::get_option(entry, option).unwrap_or(1))
        }
        (SOL_SOCKET, stream_end::SO_LINGER | stream_end::SO_DONTLINGER) => Answer::MsafdErr(WSAENOPROTOOPT),
        (SOL_SOCKET, SO_OOBINLINE) if !udp => Answer::Flex(u32::from(entry.options.oobinline)),
        (SOL_SOCKET, SO_OOBINLINE) => Answer::MsafdErr(WSAENOPROTOOPT),
        (SOL_SOCKET, SO_SNDBUF) => Answer::MsafdDword(entry.options.sndbuf),
        (SOL_SOCKET, SO_RCVBUF) => Answer::MsafdDword(entry.options.rcvbuf),
        (SOL_SOCKET, SO_SNDTIMEO) => {
            Answer::MsafdDword(entry.unsent.timeout.map_or(0, |t| t.as_millis() as u32))
        }
        (SOL_SOCKET, SO_RCVTIMEO) => {
            Answer::MsafdDword(entry.receive_timeout.map_or(0, |t| t.as_millis() as u32))
        }
        (SOL_SOCKET, SO_ERROR) => {
            if room < 4 {
                Answer::MsafdErr(WSAEFAULT)
            } else {
                still_connecting(entry);
                Answer::MsafdDword(std::mem::take(&mut entry.error))
            }
        }
        (SOL_SOCKET, SO_TYPE) => Answer::MsafdDword(if udp { SOCK_DGRAM as u32 } else { SOCK_STREAM as u32 }),
        (SOL_SOCKET, SO_GROUP_ID | SO_GROUP_PRIORITY) => Answer::MsafdDword(0),
        (SOL_SOCKET, SO_MAX_MSG_SIZE) => Answer::MsafdDword(if udp { UDP4_MAX_MSG } else { u32::MAX }),
        (SOL_SOCKET, SO_CONDITIONAL_ACCEPT) => Answer::Flex(u32::from(entry.options.conditional_accept)),
        (SOL_SOCKET, SO_PAUSE_ACCEPT) if !udp => Answer::Byte(u8::from(entry.options.pause_accept)),
        (SOL_SOCKET, SO_RANDOMIZE_PORT) if !udp => Answer::TcpipDword(u32::from(entry.options.randomize_port)),
        (SOL_SOCKET, SO_RANDOMIZE_PORT) => Answer::Byte(u8::from(entry.options.randomize_port)),
        (SOL_SOCKET, SO_PORT_SCALABILITY) if !udp => Answer::Byte(u8::from(entry.options.port_scalability)),
        (SOL_SOCKET, SO_REUSE_UNICASTPORT) if !udp => Answer::Byte(u8::from(entry.options.reuse_unicastport)),
        (SOL_SOCKET, _) => Answer::TcpipErr(if udp { WSAEINVAL } else { WSAENOPROTOOPT }),

        (IPPROTO_TCP, _) if udp => Answer::TcpipErr(WSAEINVAL),
        (IPPROTO_TCP, 1) => Answer::Byte(u8::from(entry.options.nodelay)),
        (IPPROTO_TCP, 2) => Answer::Byte(u8::from(entry.options.tcp_expedited)),
        (IPPROTO_TCP, 3) => Answer::TcpipDword(entry.options.keepidle),
        (IPPROTO_TCP, 5) => Answer::TcpipDword(entry.options.maxrt),
        (IPPROTO_TCP, 6) => Answer::Byte(u8::from(entry.options.tcp_stdurg)),
        (IPPROTO_TCP, 7) => Answer::Byte(u8::from(entry.options.tcp_nourg)),
        (IPPROTO_TCP, 8) => Answer::Byte(0),
        (IPPROTO_TCP, 9) => Answer::Byte(u8::from(entry.options.tcp_nosynretries)),
        (IPPROTO_TCP, 10) => Answer::Byte(u8::from(entry.options.tcp_timestamps)),
        (IPPROTO_TCP, 12) => Answer::TcpipDword(0),
        (IPPROTO_TCP, 13) => Answer::Byte(u8::from(entry.options.tcp_delay_fin_ack)),
        (IPPROTO_TCP, 14) => Answer::TcpipDword(entry.options.maxrtms),
        (IPPROTO_TCP, 15) => Answer::Byte(u8::from(entry.options.tcp_fastopen)),
        (IPPROTO_TCP, 16) => Answer::TcpipDword(entry.options.keepcnt),
        (IPPROTO_TCP, 17) => Answer::TcpipDword(entry.options.keepintvl),
        (IPPROTO_TCP, 18) => Answer::Byte(u8::from(entry.options.tcp_fail_icmp)),
        (IPPROTO_TCP, 19) if room < 36 => Answer::TcpipErr(WSAEFAULT),
        (IPPROTO_TCP, 19) => Answer::Empty,
        (IPPROTO_TCP, _) => Answer::TcpipErr(WSAENOPROTOOPT),

        (IPPROTO_IP, 1) => Answer::Empty,
        (IPPROTO_IP, 3 | 14) => match cmsg::get_option(&entry.control, udp, level, option) {
            Some(Ok(v)) => Answer::Flex(v),
            Some(Err(e)) => Answer::TcpipErr(e),
            None => Answer::TcpipErr(WSAENOPROTOOPT),
        },
        (IPPROTO_IP, 4) => Answer::Flex(entry.options.ttl),
        (IPPROTO_IP, 9) if udp => Answer::TcpipDword(entry.options.multicast_if),
        (IPPROTO_IP, 10) if udp => Answer::Flex(entry.options.multicast_ttl),
        (IPPROTO_IP, 11) if udp => Answer::Flex(u32::from(entry.options.multicast_loop)),
        (IPPROTO_IP, 19 | 40 | 50 | 71) => match cmsg::get_option(&entry.control, udp, level, option) {
            Some(Ok(v)) => Answer::TcpipDword(v),
            Some(Err(e)) => Answer::TcpipErr(e),
            None => Answer::TcpipErr(WSAENOPROTOOPT),
        },
        (IPPROTO_IP, 21) if udp => Answer::TcpipDword(u32::from(entry.options.hoplimit)),
        (IPPROTO_IP, 23) => Answer::TcpipDword(entry.options.protection_level),
        (IPPROTO_IP, 31) => Answer::TcpipDword(entry.options.unicast_if),
        (IPPROTO_IP, 47 | 51) if udp => Answer::TcpipDword(0),
        (IPPROTO_IP, 73) if udp && room < 4 => Answer::TcpipErr(WSAEFAULT),
        (IPPROTO_IP, 73) => Answer::TcpipErr(WSAENOTCONN),
        (IPPROTO_IP, 75) if udp => Answer::TcpipDword(u32::from(entry.options.recverr)),
        (IPPROTO_IP, 76) => Answer::TcpipDword(entry.options.user_mtu),
        (IPPROTO_IP, 2 | 9 | 10 | 11 | 21 | 47 | 51 | 75) => Answer::TcpipErr(WSAEINVAL),
        (IPPROTO_IP, _) => Answer::TcpipErr(WSAENOPROTOOPT),

        (IPPROTO_IPV6, 1) => Answer::Empty,
        (IPPROTO_IPV6, 4) => Answer::Flex(entry.options.v6_hops),
        (IPPROTO_IPV6, 9) if udp => Answer::TcpipDword(entry.options.v6_multicast_if),
        (IPPROTO_IPV6, 10) if udp => Answer::Flex(entry.options.v6_multicast_hops),
        (IPPROTO_IPV6, 11) if udp => Answer::Flex(u32::from(entry.options.v6_multicast_loop)),
        (IPPROTO_IPV6, 14) => Answer::Flex(u32::from(entry.options.v6_dontfrag)),
        (IPPROTO_IPV6, 19 | 40) => match cmsg::get_option(&entry.control, udp, level, option) {
            Some(Ok(v)) => Answer::TcpipDword(v),
            Some(Err(e)) => Answer::TcpipErr(e),
            None => Answer::TcpipErr(WSAENOPROTOOPT),
        },
        (IPPROTO_IPV6, 21) if udp => Answer::TcpipDword(u32::from(entry.options.v6_hoplimit)),
        (IPPROTO_IPV6, 23) => Answer::TcpipDword(entry.options.protection_level),
        (IPPROTO_IPV6, 27) if udp => Answer::Byte(u8::from(entry.options.v6_only)),
        (IPPROTO_IPV6, 27) => Answer::TcpipDword(u32::from(entry.options.v6_only)),
        (IPPROTO_IPV6, 31) => Answer::TcpipDword(entry.options.v6_unicast_if),
        (IPPROTO_IPV6, 71) => Answer::TcpipDword(0),
        (IPPROTO_IPV6, 72) if udp && room < 4 => Answer::TcpipErr(WSAEFAULT),
        (IPPROTO_IPV6, 72) => Answer::TcpipErr(WSAENOTCONN),
        (IPPROTO_IPV6, 75) if udp => Answer::TcpipDword(u32::from(entry.options.v6_recverr)),
        (IPPROTO_IPV6, 76) => Answer::TcpipDword(entry.options.v6_user_mtu),
        (IPPROTO_IPV6, 2 | 9 | 10 | 11 | 21 | 75) => Answer::TcpipErr(WSAEINVAL),
        (IPPROTO_IPV6, _) => Answer::TcpipErr(WSAENOPROTOOPT),

        (IPPROTO_UDP, _) if !udp => Answer::TcpipErr(WSAEINVAL),
        (IPPROTO_UDP, 1) => Answer::Byte(u8::from(entry.options.udp_nochecksum)),
        (IPPROTO_UDP, 2) => Answer::TcpipDword(entry.options.udp_send_msg_size),
        (IPPROTO_UDP, 3) => Answer::TcpipDword(entry.options.udp_coalesced_size),
        (IPPROTO_UDP, _) => Answer::TcpipErr(WSAEINVAL),

        _ => Answer::TcpipErr(WSAEINVAL),
    };

    match answer {
        Answer::Empty => {
            let _ = memory.write_u32_at(length_at, 0);
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        Answer::Byte(b) => {
            if memory.write_bytes_at(value_at, &[b]).is_none() || memory.write_u32_at(length_at, 1).is_none() {
                return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        Answer::Flex(v) => {
            let n = room.min(4);
            if memory.write_bytes_at(value_at, &v.to_le_bytes()[..n as usize]).is_none()
                || memory.write_u32_at(length_at, n).is_none()
            {
                return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        Answer::MsafdDword(v) => {
            if room < 4 {
                return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
            }
            if memory.write_u32_at(value_at, v).is_none() || memory.write_u32_at(length_at, 4).is_none() {
                return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        Answer::TcpipDword(v) => {
            if room < 4 {
                let _ = memory.write_u32_at(length_at, 0);
                return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
            }
            if memory.write_u32_at(value_at, v).is_none() || memory.write_u32_at(length_at, 4).is_none() {
                return fail(shared.ext.get_mut::<WinSockState>(), WSAEFAULT, count);
            }
            ok(shared.ext.get_mut::<WinSockState>(), 0, count)
        }
        Answer::MsafdErr(code) => fail(shared.ext.get_mut::<WinSockState>(), code, count),
        Answer::TcpipErr(code) => {
            let _ = memory.write_u32_at(length_at, 0);
            fail(shared.ext.get_mut::<WinSockState>(), code, count)
        }
    }
}
