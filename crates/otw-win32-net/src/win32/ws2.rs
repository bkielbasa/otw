//! WS2_32's Winsock 2 additions to the sockets in `winsock`: socket
//! control codes (WSAIoctl), address text in both families (inet_ntop,
//! inet_pton) and the catalogue of transport providers.
//!
//! OTW's sockets are the host's TCP and UDP over IPv4, through one
//! provider with no layered ones above it. The Microsoft extension
//! functions (AcceptEx, ConnectEx, ...) SIO_GET_EXTENSION_FUNCTION_POINTER
//! hands out are `winsock::ex`'s (#1531).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{Ipv4Addr, Ipv6Addr};

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const SOCKET_ERROR: u32 = u32::MAX;
const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;
const WSAEFAULT: u32 = 10014;
const WSAEINVAL: u32 = 10022;
const WSAENOTSOCK: u32 = 10038;
const WSAEOPNOTSUPP: u32 = 10045;
const WSAEAFNOSUPPORT: u32 = 10047;
const WSAENOBUFS: u32 = 10055;
const ERROR_INVALID_PARAMETER: u32 = 87;

const FIONBIO: u32 = 0x8004_667E;
const FIONREAD: u32 = 0x4004_667F;
const SIO_GET_EXTENSION_FUNCTION_POINTER: u32 = 0xC800_0006;
const SIO_BASE_HANDLE: u32 = 0x4800_0022;
const SIO_BSP_HANDLE: u32 = 0x4800_001B;
const SIO_BSP_HANDLE_SELECT: u32 = 0x4800_001C;
const SIO_BSP_HANDLE_POLL: u32 = 0x4800_001D;
const SIO_ADDRESS_LIST_QUERY: u32 = 0x4800_0016;
const SIO_KEEPALIVE_VALS: u32 = 0x9800_0004;
const SIO_LOOPBACK_FAST_PATH: u32 = 0x9800_0010;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WSAIoctl" => 9,
        // (inet_pton and InetPtonW take 3 arguments, not 4: a 32-bit caller's
        // stack is cleaned by the count, #2055.)
        "inet_pton" | "InetPtonW" => 3,
        "inet_ntop" | "InetNtopW" | "WSCEnumProtocols" | "WSCGetProviderPath" => 4,
        "WSAEnumProtocolsW" | "WSAEnumProtocolsA" => 3,
        "WSCGetProviderInfo" => 6,
        "getnameinfo" | "GetNameInfoW" => 7,
        _ => return addrinfo_ex::arg_count(name).or_else(|| addr_text::arg_count(name)).or_else(|| lookup::arg_count(name)).or_else(|| name_spaces::arg_count(name)),
    })
}

/// GetAddrInfoExW and its kin (#1643).
pub mod addrinfo_ex;

/// WSAStringToAddress, WSAAddressToString and WSAHtonl's kin (#1906).
pub mod addr_text;

/// WSALookupServiceBegin, Next and End: the networks, a host's name and
/// addresses (#2132).
pub mod lookup;
#[cfg(test)]
mod lookup_tests;

/// WSAEnumNameSpaceProviders (#2265).
pub mod name_spaces;

/// What `winsock` knows of a socket: whether it is one, and its type
/// (SOCK_STREAM 1, SOCK_DGRAM 2).
pub struct Socket {
    pub kind: i32,
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    dispatch_looked(ctx, memory, name, args, None)
}

/// `dispatch`, a lookup call's name answered already, without the
/// process's lock (`looked`, #1735).
pub(crate) fn dispatch_looked(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], looked: Option<&crate::win32::winsock::Looked>) -> Option<ApiOutcome> {
    if addrinfo_ex::arg_count(name).is_some() {
        return addrinfo_ex::dispatch(ctx, memory, name, args, looked);
    }
    if addr_text::arg_count(name).is_some() {
        return addr_text::dispatch(ctx, memory, name, args);
    }
    if lookup::arg_count(name).is_some() { return lookup::dispatch(ctx, memory, name, args); }
    if name_spaces::arg_count(name).is_some() { return name_spaces::dispatch(ctx, memory, name, args); }
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let set_error = |code: u32| crate::win32::winsock::set_last_error(ctx, code);
    let value = match name {
        // (socket, code, in, in length, out, out length, &returned,
        // overlapped, completion): completed at once.
        "WSAIoctl" => {
            let Some(socket) = crate::win32::winsock::socket(ctx, args[0]) else {
                set_error(WSAENOTSOCK);
                return Some(ApiOutcome::new(SOCKET_ERROR, count));
            };
            // (Its failures leave the count returned as it was.)
            if args[1] == SIO_GET_EXTENSION_FUNCTION_POINTER {
                return Some(crate::win32::winsock::ex::lookup(ctx, memory, args));
            }
            // (Nothing written to the count of bytes returned, #1546.)
            // (The input, the output and the count whole: a 64-bit
            // program's may be above 4 GiB, #1979.)
            let counted = crate::win32::x64::whole_arg(ctx, args, 6);
            if args[1] == crate::win32::winsock::unreachable::SIO_UDP_CONNRESET {
                let input = crate::win32::x64::whole_arg(ctx, args, 2);
                let code = crate::win32::winsock::unreachable::control(ctx, memory, args[0], input, args[3]).err().unwrap_or(0);
                set_error(code);
                return Some(ApiOutcome::new(if code == 0 { 0 } else { SOCKET_ERROR }, count));
            }
            match ioctl(ctx, memory, args, &socket) {
                Ok(returned) => {
                    if counted != 0 {
                        let _ = memory.write_u32_at(counted, returned);
                    }
                    set_error(0);
                    0
                }
                Err((code, returned)) => {
                    // (The base-handle codes leave the count as it was:
                    // `afdpoll2289.c base-tcp-null`, #2289.)
                    let base = matches!(args[1], SIO_BASE_HANDLE | SIO_BSP_HANDLE | SIO_BSP_HANDLE_SELECT | SIO_BSP_HANDLE_POLL);
                    if counted != 0 && !base {
                        let _ = memory.write_u32_at(counted, returned);
                    }
                    set_error(code);
                    SOCKET_ERROR
                }
            }
        }
        // (family, address, buffer, length): the buffer, or NULL.
        "inet_ntop" | "InetNtopW" => {
            let wide = name == "InetNtopW";
            // (The address and the buffer whole, the buffer given back
            // whole: a 64-bit program's may be above 4 GiB, #2055.)
            let (address_at, buffer) = (crate::win32::x64::whole_arg(ctx, args, 1), crate::win32::x64::whole_arg(ctx, args, 2));
            let text = match args[0] {
                AF_INET => memory.read_bytes_at(address_at, 4).map(|b| Ipv4Addr::new(b[0], b[1], b[2], b[3]).to_string()),
                AF_INET6 => memory.read_bytes_at(address_at, 16).map(|b| ipv6_text(&b)),
                _ => {
                    set_error(WSAEAFNOSUPPORT);
                    return Some(ApiOutcome::new(0, count));
                }
            };
            let Some(text) = text else {
                set_error(WSAEFAULT);
                return Some(ApiOutcome::new(0, count));
            };
            if buffer == 0 || (args[3] as usize) < text.len() + 1 {
                set_error(ERROR_INVALID_PARAMETER);
                return Some(ApiOutcome::new(0, count));
            }
            if wide {
                let units: Vec<u16> = text.encode_utf16().collect();
                crate::win32::unicode::write_wide_at(memory, buffer, &units, true);
            } else {
                let _ = memory.write_bytes_at(buffer, &[text.as_bytes(), &[0]].concat());
            }
            crate::win32::x64::give_back(ctx, buffer)
        }
        // (family, text, address): 1, 0 for text that is no address, -1
        // for a family that is not one.
        "inet_pton" | "InetPtonW" => {
            let (text_at, address_at) = (crate::win32::x64::whole_arg(ctx, args, 1), crate::win32::x64::whole_arg(ctx, args, 2));
            let text = if name == "InetPtonW" {
                String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, text_at))
            } else {
                String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, text_at)).into_owned()
            };
            match args[0] {
                AF_INET => match text.parse::<Ipv4Addr>() {
                    Ok(address) => {
                        let _ = memory.write_bytes_at(address_at, &address.octets());
                        1
                    }
                    Err(_) => 0,
                },
                AF_INET6 => match text.parse::<Ipv6Addr>() {
                    Ok(address) => {
                        let _ = memory.write_bytes_at(address_at, &address.octets());
                        1
                    }
                    Err(_) => 0,
                },
                _ => {
                    set_error(WSAEAFNOSUPPORT);
                    SOCKET_ERROR
                }
            }
        }
        // (provider GUID, path, &length in characters, &error): the
        // provider's DLL, unexpanded.
        "WSCGetProviderPath" => {
            // (The GUID, the path, its length and the error whole: a
            // 64-bit program's may be above 4 GiB, #2028.)
            let whole = |index| crate::win32::x64::whole_arg(ctx, args, index);
            let guid = memory.read_bytes_at(whole(0), 16).unwrap_or_default();
            let error = |memory: &mut dyn GuestMemory, code: u32| {
                let _ = memory.write_u32_at(whole(3), code);
                Some(ApiOutcome::new(SOCKET_ERROR, count))
            };
            if guid != MSAFD {
                return error(memory, WSAEINVAL);
            }
            let path: Vec<u16> = PROVIDER_PATH.encode_utf16().collect();
            let room = memory.read_u32_at(whole(2)).unwrap_or(0);
            let _ = memory.write_u32_at(whole(2), path.len() as u32 + 1);
            if whole(1) == 0 || room < path.len() as u32 + 1 {
                return error(memory, WSAEFAULT);
            }
            crate::win32::unicode::write_wide_at(memory, whole(1), &path, true);
            0
        }
        // (provider GUID, type, info, &size, flags, &error): a base
        // provider belongs to no layered-provider categories
        // (ProviderInfoLspCategories 0); it keeps no audit record (1).
        "WSCGetProviderInfo" => {
            let whole = |index| crate::win32::x64::whole_arg(ctx, args, index);
            let guid = memory.read_bytes_at(whole(0), 16).unwrap_or_default();
            let code = if guid != MSAFD || args[1] != 0 || args[4] != 0 {
                WSAEINVAL
            } else if whole(2) == 0 || memory.read_u32_at(whole(3)).unwrap_or(0) < 4 {
                let _ = memory.write_u32_at(whole(3), 4);
                WSAEFAULT
            } else {
                let _ = memory.write_u32_at(whole(2), 0);
                let _ = memory.write_u32_at(whole(3), 4);
                0
            };
            if code != 0 {
                let _ = memory.write_u32_at(whole(5), code);
                return Some(ApiOutcome::new(SOCKET_ERROR, count));
            }
            0
        }
        // ([protocols,] buffer, &length[, &error]): the providers, or
        // SOCKET_ERROR with the length needed.
        "WSCEnumProtocols" | "WSAEnumProtocolsW" | "WSAEnumProtocolsA" => {
            let whole = |index| crate::win32::x64::whole_arg(ctx, args, index);
            let wide = name != "WSAEnumProtocolsA";
            let wanted = if whole(0) == 0 { None } else { Some(read_protocols(memory, whole(0))) };
            let providers: Vec<Provider> = PROVIDERS.iter().copied().filter(|p| wanted.as_ref().is_none_or(|w| w.contains(&p.protocol))).collect();
            let mut infos: Vec<Vec<u8>> = providers.iter().map(|p| p.info(wide)).collect();
            // AF_UNIX's after TCP's, as Windows lists it (`afunix2175.c`
            // `proto index=1`; its protocol is 0, which no list names, #2175).
            if wanted.is_none() {
                infos.insert(infos.len().min(1), crate::win32::winsock::unix::protocol_info(wide));
            }
            let entry = if wide { PROTOCOL_INFO_W } else { PROTOCOL_INFO_A };
            let needed = entry * infos.len() as u32;
            let room = memory.read_u32_at(whole(2)).unwrap_or(0);
            let error_at = (name == "WSCEnumProtocols").then(|| whole(3));
            if whole(1) == 0 || room < needed {
                let _ = memory.write_u32_at(whole(2), needed);
                match error_at {
                    Some(at) => {
                        let _ = memory.write_u32_at(at, WSAENOBUFS);
                    }
                    None => set_error(WSAENOBUFS),
                }
                return Some(ApiOutcome::new(SOCKET_ERROR, count));
            }
            // (WSAPROTOCOL_INFO has no pointers: the same in both layouts.)
            for (index, info) in infos.iter().enumerate() {
                let _ = memory.write_bytes_at(whole(1) + index as u64 * u64::from(entry), info);
            }
            infos.len() as u32
        }
        // (address, its length, host, host length, service, service
        // length, flags): 0, or the error (also the last error).
        "getnameinfo" | "GetNameInfoW" => {
            let wide = name == "GetNameInfoW";
            // (The address and the two buffers whole: a 64-bit program's
            // may be above 4 GiB, #2055.)
            let (address_at, host_at, service_at) = {
                let whole = |index| crate::win32::x64::whole_arg(ctx, args, index);
                (whole(0), whole(2), whole(4))
            };
            let address = memory.read_bytes_at(address_at, (args[1] as usize).min(128)).filter(|_| address_at != 0).unwrap_or_default();
            let result = name_info(&address, args[6], &crate::win32::netcfg::host_name()).and_then(|(host, service)| {
                let wanted_host = host_at != 0 && args[3] != 0;
                let wanted_service = service_at != 0 && args[5] != 0;
                if !wanted_host && !wanted_service {
                    return Err(WSAHOST_NOT_FOUND);
                }
                let fits = |text: &str, room: u32| (text.len() as u32) < room;
                if (wanted_host && !fits(&host, args[3])) || (wanted_service && !fits(&service, args[5])) {
                    return Err(WSAEFAULT);
                }
                for (wanted, at, text) in [(wanted_host, host_at, &host), (wanted_service, service_at, &service)] {
                    if !wanted {
                        continue;
                    }
                    if wide {
                        let units: Vec<u16> = text.encode_utf16().collect();
                        crate::win32::unicode::write_wide_at(memory, at, &units, true);
                    } else {
                        let _ = memory.write_bytes_at(at, &[text.as_bytes(), &[0]].concat());
                    }
                }
                Ok(())
            });
            match result {
                Ok(()) => 0,
                Err(code) => {
                    set_error(code);
                    code
                }
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

const WSAHOST_NOT_FOUND: u32 = 11001;
/// getnameinfo's flags.
const NI_NUMERICHOST: u32 = 0x02;
const NI_NAMEREQD: u32 = 0x04;
const NI_NUMERICSERV: u32 = 0x08;
const NI_DGRAM: u32 = 0x10;

/// getnameinfo's host and service for a SOCKADDR (`address`, as long as
/// the caller said), or the error. OTW looks no names up in reverse DNS:
/// a host is its address in text, but this machine's own (loopback) is
/// its name, as on Windows; with NI_NAMEREQD an address with no name
/// fails. A service is its name where it has a well-known one.
pub fn name_info(address: &[u8], flags: u32, local: &str) -> Result<(String, String), u32> {
    if address.len() < 2 {
        return Err(WSAEFAULT);
    }
    let family = u16::from_le_bytes([address[0], address[1]]) as u32;
    let (numeric, loopback) = match family {
        AF_INET if address.len() >= 16 => {
            let ip = Ipv4Addr::new(address[4], address[5], address[6], address[7]);
            (ip.to_string(), ip.is_loopback())
        }
        AF_INET6 if address.len() >= 28 => {
            let text = ipv6_text(&address[8..24]);
            let scope = u32::from_le_bytes([address[24], address[25], address[26], address[27]]);
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&address[8..24]);
            let loopback = Ipv6Addr::from(octets).is_loopback();
            (if scope != 0 { format!("{text}%{scope}") } else { text }, loopback)
        }
        AF_INET | AF_INET6 => return Err(WSAEFAULT),
        _ => return Err(WSAEAFNOSUPPORT),
    };
    let host = if flags & NI_NUMERICHOST != 0 {
        numeric
    } else if loopback && !local.is_empty() {
        local.to_string()
    } else if flags & NI_NAMEREQD != 0 {
        return Err(WSAHOST_NOT_FOUND);
    } else {
        numeric
    };
    let port = u16::from_be_bytes([address[2], address[3]]);
    let protocol: &[u8] = if flags & NI_DGRAM != 0 { b"udp" } else { b"tcp" };
    let service = match crate::win32::winsock::service_name(port, protocol) {
        Some((name, _)) if flags & NI_NUMERICSERV == 0 => name.to_string(),
        _ => port.to_string(),
    };
    Ok((host, service))
}

/// IPv6 text as Windows writes it (RFC 5952; an IPv4-mapped address
/// ends in its dotted quad).
pub fn ipv6_text(bytes: &[u8]) -> String {
    let mut octets = [0u8; 16];
    octets.copy_from_slice(&bytes[..16]);
    Ipv6Addr::from(octets).to_string()
}

/// Carry out a socket control code: the bytes returned, or the error and
/// the bytes the output needs.
fn ioctl(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], socket: &Socket) -> Result<u32, (u32, u32)> {
    // (Whole, #1979.)
    let (input, output) = (crate::win32::x64::whole_arg(ctx, args, 2), crate::win32::x64::whole_arg(ctx, args, 4));
    let (input_length, output_length) = (args[3], args[5]);
    let size = memory.ptr_size();
    match args[1] {
        FIONBIO | FIONREAD => {
            let value = if args[1] == FIONBIO { input } else { output };
            let length = if args[1] == FIONBIO { input_length } else { output_length };
            if value == 0 || length < 4 {
                return Err((WSAEFAULT, 0));
            }
            let code = crate::win32::winsock::ioctlsocket_call(ctx, memory, args[0], args[1], value);
            if code != 0 {
                return Err((code, 0));
            }
            Ok(if args[1] == FIONREAD { 4 } else { 0 })
        }
        // No layered providers: the socket is its own base.
        SIO_BASE_HANDLE | SIO_BSP_HANDLE | SIO_BSP_HANDLE_SELECT | SIO_BSP_HANDLE_POLL => {
            if output == 0 || output_length < size {
                return Err((WSAEFAULT, size));
            }
            let _ = memory.write_ptr_at(output, args[0] as u64);
            Ok(size)
        }
        // SOCKET_ADDRESS_LIST: the machine's own addresses.
        SIO_ADDRESS_LIST_QUERY => {
            let addresses: Vec<Ipv4Addr> = crate::win32::winsock::local_ipv4().into_iter().collect();
            let bytes = address_list(&addresses, output, size);
            if output == 0 || output_length < bytes.len() as u32 {
                return Err((WSAEFAULT, bytes.len() as u32));
            }
            let _ = memory.write_bytes_at(output, &bytes);
            Ok(bytes.len() as u32)
        }
        // The host's TCP keeps its own keep-alive timing; OTW cannot set it.
        SIO_KEEPALIVE_VALS if socket.kind == 1 => {
            if input == 0 || input_length < 12 {
                return Err((WSAEFAULT, 0));
            }
            Err((WSAEOPNOTSUPP, 0))
        }
        SIO_LOOPBACK_FAST_PATH => Err((WSAEOPNOTSUPP, 0)),
        _ => Err((WSAEINVAL, 0)),
    }
}

/// A SOCKET_ADDRESS_LIST at `at`: the count, one SOCKET_ADDRESS
/// (lpSockaddr, iSockaddrLength) per address, then the SOCKADDR_INs.
pub fn address_list(addresses: &[Ipv4Addr], at: u64, size: u32) -> Vec<u8> {
    let entry = 2 * size;
    let header = size; // iAddressCount, padded to the entries' alignment
    let sockaddrs = header + entry * addresses.len() as u32;
    let mut bytes = vec![0u8; (sockaddrs + 16 * addresses.len() as u32) as usize];
    bytes[..4].copy_from_slice(&(addresses.len() as u32).to_le_bytes());
    for (index, address) in addresses.iter().enumerate() {
        let entry_at = (header + entry * index as u32) as usize;
        let sockaddr_at = sockaddrs + 16 * index as u32;
        bytes[entry_at..entry_at + size as usize].copy_from_slice(&(at + sockaddr_at as u64).to_le_bytes()[..size as usize]);
        bytes[entry_at + size as usize..entry_at + size as usize + 4].copy_from_slice(&16u32.to_le_bytes());
        let s = sockaddr_at as usize;
        bytes[s..s + 2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
        bytes[s + 4..s + 8].copy_from_slice(&address.octets());
    }
    bytes
}

fn read_protocols(memory: &mut dyn GuestMemory, va: u64) -> Vec<i32> {
    (0..64).map_while(|i| memory.read_u32_at(va + 4 * i).filter(|&p| p != 0).map(|p| p as i32)).collect()
}

/// WSAPROTOCOL_INFOW and WSAPROTOCOL_INFOA sizes.
const PROTOCOL_INFO_W: u32 = 628;
const PROTOCOL_INFO_A: u32 = 372;

/// A transport provider of the catalogue.
#[derive(Clone, Copy, Debug)]
pub struct Provider {
    pub name: &'static str,
    pub kind: i32,
    pub protocol: i32,
    pub catalog_id: u32,
    pub service_flags: u32,
    pub message_size: u32,
}

/// The base providers of OTW's IPv4 sockets, as Windows' MSAFD names them.
pub const PROVIDERS: [Provider; 2] = [
    // XP1_GUARANTEED_DELIVERY | GUARANTEED_ORDER | GRACEFUL_CLOSE |
    // EXPEDITED_DATA | IFS_HANDLES
    Provider { name: "MSAFD Tcpip [TCP/IP]", kind: 1, protocol: 6, catalog_id: 1001, service_flags: 0x2_0066, message_size: 0 },
    // XP1_CONNECTIONLESS | MESSAGE_ORIENTED | SUPPORT_BROADCAST |
    // SUPPORT_MULTIPOINT | IFS_HANDLES
    Provider { name: "MSAFD Tcpip [UDP/IP]", kind: 2, protocol: 17, catalog_id: 1002, service_flags: 0x2_0609, message_size: 65527 },
];

/// Where the MSAFD provider lives.
const PROVIDER_PATH: &str = r"%SystemRoot%\system32\mswsock.dll";

/// The MSAFD provider's GUID, {E70F1AA0-AB8B-11CF-8CA3-00805F48A192}.
const MSAFD: [u8; 16] = [0xA0, 0x1A, 0x0F, 0xE7, 0x8B, 0xAB, 0xCF, 0x11, 0x8C, 0xA3, 0x00, 0x80, 0x5F, 0x48, 0xA1, 0x92];

impl Provider {
    /// Its WSAPROTOCOL_INFOW, or WSAPROTOCOL_INFOA.
    pub fn info(&self, wide: bool) -> Vec<u8> {
        let mut bytes = vec![0u8; if wide { PROTOCOL_INFO_W } else { PROTOCOL_INFO_A } as usize];
        let put = |bytes: &mut Vec<u8>, at: usize, value: u32| bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        put(&mut bytes, 0, self.service_flags);
        put(&mut bytes, 16, 0x8); // PFL_MATCHES_PROTOCOL_ZERO
        bytes[20..36].copy_from_slice(&MSAFD);
        put(&mut bytes, 36, self.catalog_id);
        put(&mut bytes, 40, 1); // ChainLen 1: a base provider
        put(&mut bytes, 72, 2); // iVersion
        put(&mut bytes, 76, AF_INET);
        put(&mut bytes, 80, 16); // iMaxSockAddr
        put(&mut bytes, 84, 16); // iMinSockAddr
        put(&mut bytes, 88, self.kind as u32);
        put(&mut bytes, 92, self.protocol as u32);
        put(&mut bytes, 96, 0); // iProtocolMaxOffset
        put(&mut bytes, 100, 0); // iNetworkByteOrder: BIGENDIAN
        put(&mut bytes, 104, 0); // iSecurityScheme: SECURITY_PROTOCOL_NONE
        put(&mut bytes, 108, self.message_size);
        if wide {
            for (index, unit) in self.name.encode_utf16().enumerate() {
                bytes[116 + 2 * index..118 + 2 * index].copy_from_slice(&unit.to_le_bytes());
            }
        } else {
            bytes[116..116 + self.name.len()].copy_from_slice(self.name.as_bytes());
        }
        bytes
    }
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
    }

    /// A sockaddr_in for `ip`:`port`.
    fn v4(ip: [u8; 4], port: u16) -> Vec<u8> {
        let mut bytes = vec![0u8; 16];
        bytes[0..2].copy_from_slice(&2u16.to_le_bytes());
        bytes[2..4].copy_from_slice(&port.to_be_bytes());
        bytes[4..8].copy_from_slice(&ip);
        bytes
    }

    #[test]
    fn name_info_gives_addresses_and_services() {
        let host = "OTW-PC";
        // No reverse lookup: the address, its well-known service.
        assert_eq!(name_info(&v4([93, 184, 216, 34], 443), 0, host), Ok(("93.184.216.34".into(), "https".into())));
        assert_eq!(name_info(&v4([93, 184, 216, 34], 443), NI_NUMERICSERV, host), Ok(("93.184.216.34".into(), "443".into())));
        assert_eq!(name_info(&v4([10, 0, 0, 1], 8080), 0, host), Ok(("10.0.0.1".into(), "8080".into())));
        // This machine has its name.
        assert_eq!(name_info(&v4([127, 0, 0, 1], 80), 0, host), Ok((host.into(), "http".into())));
        assert_eq!(name_info(&v4([127, 0, 0, 1], 80), NI_NUMERICHOST, host).unwrap().0, "127.0.0.1");
        // A name required where there is none.
        assert_eq!(name_info(&v4([10, 0, 0, 1], 80), NI_NAMEREQD, host), Err(WSAHOST_NOT_FOUND));
        // Datagram services: http is TCP's.
        assert_eq!(name_info(&v4([10, 0, 0, 1], 80), NI_DGRAM, host).unwrap().1, "80");
        // IPv6, with its scope.
        let mut v6 = vec![0u8; 28];
        v6[0..2].copy_from_slice(&23u16.to_le_bytes());
        v6[2..4].copy_from_slice(&80u16.to_be_bytes());
        v6[8..10].copy_from_slice(&[0xFE, 0x80]);
        v6[23] = 1;
        v6[24] = 5;
        assert_eq!(name_info(&v6, 0, host), Ok(("fe80::1%5".into(), "http".into())));
        // Too short, or not an address family OTW has.
        assert_eq!(name_info(&v4([1, 2, 3, 4], 1)[..8], 0, host), Err(WSAEFAULT));
        let mut other = v4([1, 2, 3, 4], 1);
        other[0] = 17;
        assert_eq!(name_info(&other, 0, host), Err(WSAEAFNOSUPPORT));
    }

    #[test]
    fn getnameinfo_writes_what_fits() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let _ = memory.write_bytes(0x1000, &v4([10, 0, 0, 1], 443));
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: [u32; 7]| dispatch(&ctx, memory, name, &args).unwrap().value;
        assert_eq!(call(&mut memory, "getnameinfo", [0x1000, 16, 0x2000, 64, 0x3000, 32, 0]), 0);
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x2000), b"10.0.0.1");
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x3000), b"https");
        assert_eq!(call(&mut memory, "GetNameInfoW", [0x1000, 16, 0x4000, 64, 0, 0, 0]), 0);
        assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut memory, 0x4000)), "10.0.0.1");
        // A host buffer too small; nothing asked for.
        assert_eq!(call(&mut memory, "getnameinfo", [0x1000, 16, 0x2000, 8, 0, 0, 0]), WSAEFAULT);
        assert_eq!(call(&mut memory, "getnameinfo", [0x1000, 16, 0, 0, 0, 0, 0]), WSAHOST_NOT_FOUND);
    }

    #[test]
    fn ipv6_text_is_compressed_and_maps_ipv4() {
        let mut bytes = [0u8; 16];
        bytes[15] = 1;
        assert_eq!(ipv6_text(&bytes), "::1");
        let mapped: Vec<u8> = [0u8; 10].into_iter().chain([0xFF, 0xFF, 192, 168, 1, 2]).collect();
        assert_eq!(ipv6_text(&mapped), "::ffff:192.168.1.2");
        let doc: Vec<u8> = [0x20, 0x01, 0x0d, 0xb8].into_iter().chain([0; 11]).chain([1]).collect();
        assert_eq!(ipv6_text(&doc), "2001:db8::1");
    }

    #[test]
    fn address_lists_point_at_their_own_sockaddrs() {
        let list = address_list(&[Ipv4Addr::new(10, 0, 2, 15)], 0x1000, 8);
        assert_eq!(list.len(), 8 + 16 + 16);
        assert_eq!(&list[..4], &[1, 0, 0, 0]);
        assert_eq!(u64::from_le_bytes(list[8..16].try_into().unwrap()), 0x1000 + 24);
        assert_eq!(&list[16..20], &[16, 0, 0, 0]);
        assert_eq!(&list[24..26], &[2, 0]);
        assert_eq!(&list[28..32], &[10, 0, 2, 15]);
        assert_eq!(address_list(&[], 0x1000, 8).len(), 8);
        assert_eq!(address_list(&[Ipv4Addr::LOCALHOST], 0x1000, 4).len(), 4 + 8 + 16);
    }

    #[test]
    fn the_provider_has_a_path() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let _ = memory.write_bytes(0x100, &MSAFD);
        let _ = memory.write_u32(0x200, 4);
        let call = |memory: &mut Sparse| dispatch(&ctx, memory, "WSCGetProviderPath", &[0x100, 0x300, 0x200, 0x204]).unwrap().value;
        assert_eq!(call(&mut memory), SOCKET_ERROR);
        assert_eq!(memory.read_u32(0x204), Some(WSAEFAULT));
        assert_eq!(memory.read_u32(0x200), Some(PROVIDER_PATH.len() as u32 + 1));
        assert_eq!(call(&mut memory), 0);
        assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut memory, 0x300)), PROVIDER_PATH);
        let _ = memory.write_bytes(0x100, &[0; 16]);
        assert_eq!(call(&mut memory), SOCKET_ERROR);
        assert_eq!(memory.read_u32(0x204), Some(WSAEINVAL));
    }

    #[test]
    fn the_provider_is_in_no_categories() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let _ = memory.write_bytes(0x100, &MSAFD);
        let _ = memory.write_u32(0x200, 4);
        let _ = memory.write_u32(0x300, 0xFF);
        let mut call = |kind: u32| dispatch(&ctx, &mut memory, "WSCGetProviderInfo", &[0x100, kind, 0x300, 0x200, 0, 0x204]).unwrap().value;
        assert_eq!(call(0), 0);
        assert_eq!(call(1), SOCKET_ERROR);
        assert_eq!(memory.read_u32(0x300), Some(0));
        assert_eq!(memory.read_u32(0x204), Some(WSAEINVAL));
    }

    #[test]
    fn providers_describe_tcp_and_udp() {
        let tcp = PROVIDERS[0].info(true);
        assert_eq!(tcp.len(), 628);
        assert_eq!(u32::from_le_bytes(tcp[76..80].try_into().unwrap()), AF_INET);
        assert_eq!(u32::from_le_bytes(tcp[88..92].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(tcp[92..96].try_into().unwrap()), 6);
        assert_eq!(&tcp[116..118], &[b'M', 0]);
        assert_eq!(u32::from_le_bytes(tcp[40..44].try_into().unwrap()), 1);
        let udp = PROVIDERS[1].info(false);
        assert_eq!(udp.len(), 372);
        assert_eq!(&udp[116..121], b"MSAFD");
    }
}
